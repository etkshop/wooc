mod ai;
mod blob_content;
mod commercial;
mod commercial_memory;
mod payments;
mod control;
mod counterparty;
mod crm;
mod customer;
mod customer_memory;
mod equipment;
mod tasks;
mod document_intel;
mod document_archive;
mod document_extraction;
mod docx_extraction;
mod identification;
mod inn;
mod invoice_parser;
mod send_preflight;
mod local;
mod mail_identity;
mod mail_sync;
mod ocr;
mod outbox;
mod performance;
mod search;
mod secrets;
use secrets::SecretStore;
mod stage3;
mod storage_backup;
#[cfg(test)]
mod perf_bench;
use local::mail_move_worker;

fn parse_participant_addresses(value: &str) -> Vec<String> {
    let Ok(addresses) = mailparse::addrparse(value) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for address in addresses.iter() {
        match address {
            mailparse::MailAddr::Single(single) => result.push(single.addr.clone()),
            mailparse::MailAddr::Group(group) => {
                result.extend(group.addrs.iter().map(|a| a.addr.clone()))
            }
        }
    }
    result
}

#[derive(serde::Serialize)]
struct SubmissionResult {
    operation_id: String,
    status: String,
}
#[tauri::command]
fn outgoing_draft_submission(
    draft_id: String,
    app_handle: tauri::AppHandle,
) -> Result<Option<SubmissionResult>, String> {
    use rusqlite::OptionalExtension;
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.query_row("SELECT o.operation_id,o.status FROM outgoing_drafts d JOIN outgoing_operations o ON o.operation_id=d.operation_id WHERE d.id=?1",params![draft_id],|r|Ok(SubmissionResult{operation_id:r.get(0)?,status:r.get(1)?})).optional().map_err(|e|e.to_string())
}

#[derive(serde::Serialize)]
struct OutgoingOperationSummary {
    operation_id: String,
    account_key: String,
    status: String,
    created_at: i64,
    error: Option<String>,
    subject: String,
    recipient: String,
    warning_dismissed: bool,
}
#[tauri::command(async)]
fn local_sent_messages(
    operation_id: Option<String>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<serde_json::Value>, String> {
    let db = open_mail_read_cache(&cache_path(&app_handle)?)?;
    local_sent_messages_at(&db,operation_id)
}
fn local_sent_messages_at(db:&Connection,operation_id:Option<String>)->Result<Vec<serde_json::Value>,String>{
    use mailparse::MailHeaderMap;
    let measure_size=operation_id.is_some();
    let mut stmt=db.prepare("SELECT operation_id,account_key,created_at,status,raw FROM outgoing_operations o WHERE (?1 IS NULL OR o.operation_id=?1) AND status IN ('accepted','append_pending','synced') ORDER BY created_at DESC LIMIT 500").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([operation_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Vec<u8>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        let (id, key, date, status, raw) = row.map_err(|e| e.to_string())?;
        let Ok((_, _, login)) =
            serde_json::from_str::<(String, u16, String)>(key.strip_prefix("smtp:").unwrap_or(""))
        else {
            continue;
        };
        let Ok(mail) = mailparse::parse_mail(&raw) else {
            continue;
        };
        let header = |name: &str| mail.headers.get_first_value(name).unwrap_or_default();
        let body = mime_body(&mail,"text/plain").unwrap_or_default();
        let html = mime_body(&mail,"text/html");
        let message_id = header("Message-ID");
        if message_id.is_empty() {
            continue;
        }

        // List metadata from the retained SMTP original without decoding attachment bytes.
        let mut attachments = Vec::new();
        visit_attachment_parts(&mail,"1",&mut |part,path,filename| {
            attachments.push(serde_json::json!({
                "partPath":path,"filename":decode_filename(filename),"mimeType":part.ctype.mimetype,"size":if measure_size {part.get_body_raw().map(|bytes|bytes.len() as i64).unwrap_or(-1)} else {-1}
            }));
            Ok(())
        })?;
        let has_attachment = !attachments.is_empty();
        result.push(serde_json::json!({"id":id,"login":login,"date":date,"status":status,"messageId":message_id,"inReplyTo":header("In-Reply-To"),"references":header("References"),"subject":header("Subject"),"recipient":header("To"),"body":body,"html":html,"hasAttachment":has_attachment,"attachments":attachments}));
    }
    Ok(result)
}

#[derive(serde::Serialize)]
struct OutgoingStatus {
    status:String,
    error:Option<String>,
}
#[tauri::command(async)]
fn outgoing_operation_status(operation_id:String,app_handle:tauri::AppHandle)->Result<OutgoingStatus,String>{
    let db=open_mail_read_cache(&cache_path(&app_handle)?)?;
    db.query_row("SELECT status,error FROM outgoing_operations WHERE operation_id=?1",[operation_id],|r|Ok(OutgoingStatus{status:r.get(0)?,error:r.get(1)?})).map_err(|e|e.to_string())
}

#[tauri::command(async)]
fn list_outgoing_operations(
    app_handle: tauri::AppHandle,
) -> Result<Vec<OutgoingOperationSummary>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT o.operation_id,o.account_key,o.status,o.created_at,o.error,o.raw,EXISTS(SELECT 1 FROM settings s WHERE s.key='sent-warning-dismissed:'||o.operation_id) FROM outgoing_operations o ORDER BY o.created_at DESC,o.operation_id LIMIT 500").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Vec<u8>>(5)?,
                r.get::<_, bool>(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        use mailparse::MailHeaderMap;
        let (operation_id, account_key, status, created_at, error, raw, warning_dismissed) =
            row.map_err(|e| e.to_string())?;
        let parsed = mailparse::parse_headers(&raw).ok();
        let subject = parsed.as_ref().and_then(|(headers,_)| headers.get_first_value("Subject")).unwrap_or_default();
        let recipient = parsed.as_ref().and_then(|(headers,_)| headers.get_first_value("To")).unwrap_or_default();
        result.push(OutgoingOperationSummary {
            operation_id,
            account_key,
            status,
            created_at,
            error,
            subject,
            recipient,
            warning_dismissed,
        });
    }
    Ok(result)
}

// Acknowledgement changes journal visibility only. Keep the original MIME,
// SMTP/IMAP status, error evidence and reconciliation safeguards untouched.
fn dismiss_sent_warnings_at(db: &Connection, ids: &[String]) -> Result<usize,String> {
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let mut count=0;
    for id in ids {
        count+=tx.execute("INSERT OR IGNORE INTO settings(key,payload) SELECT 'sent-warning-dismissed:'||operation_id,'true' FROM outgoing_operations WHERE operation_id=?1 AND status IN ('accepted','append_pending')",[id]).map_err(|e|e.to_string())?;
    }
    tx.commit().map_err(|e|e.to_string())?;
    Ok(count)
}

#[tauri::command(async)]
fn dismiss_sent_warnings(operation_ids:Vec<String>,app_handle:tauri::AppHandle)->Result<usize,String>{
    if operation_ids.len()>500 {return Err("Выберите не более 500 операций".into());}
    let db=open_cache(&cache_path(&app_handle)?)?;
    let count=dismiss_sent_warnings_at(&db,&operation_ids)?;
    if count>0 {let _=app_handle.emit("outgoing-warning-changed",());}
    Ok(count)
}

#[tauri::command(async)]
fn restore_sent_warning(operation_id:String,app_handle:tauri::AppHandle)->Result<(),String>{
    let db=open_cache(&cache_path(&app_handle)?)?;
    let changed=db.execute("DELETE FROM settings WHERE key=?1",[format!("sent-warning-dismissed:{operation_id}")]).map_err(|e|e.to_string())?;
    if changed>0 {let _=app_handle.emit("outgoing-warning-changed",());}
    Ok(())
}

fn migrate_legacy_drafts(db: &Connection) -> Result<(), String> {
    use rusqlite::OptionalExtension;
    let done: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=12)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if done {
        return Ok(());
    }
    let legacy: Option<String> = db
        .query_row("SELECT payload FROM settings WHERE key='drafts'", [], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(raw) = legacy {
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&raw).map_err(|e| format!("Legacy drafts: {}", e))?;
        for (index, row) in rows.iter().enumerate() {
            let field = |key: &str| {
                row.get(key)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned()
            };
            let split = |value: String| {
                value
                    .split([';', ','])
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            let to = field("to");
            let draft = OutgoingDraft {
                attachments: Vec::new(),
                to: split(if to.is_empty() { field("address") } else { to }),
                cc: split(field("cc")),
                bcc: split(field("bcc")),
                subject: field("subject"),
                body: field("body"),
                html: None,
                signature_id: None,
                in_reply_to: row
                    .get("inReplyTo")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                references: row
                    .get("references")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            };
            let id = format!(
                "legacy-{}-{}",
                row.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
                index
            );
            let updated = row
                .get("timestamp")
                .and_then(|v| v.as_i64())
                .or_else(|| row.get("id").and_then(|v| v.as_i64()))
                .unwrap_or(0)
                / 1000;
            db.execute(
                "INSERT OR IGNORE INTO outgoing_drafts(id,payload,updated_at) VALUES(?1,?2,?3)",
                params![
                    id,
                    serde_json::to_string(&draft).map_err(|e| e.to_string())?,
                    updated
                ],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    db.execute("INSERT INTO storage_migrations VALUES(12)", [])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct StoredDraft {
    id: String,
    account_key: Option<String>,
    draft: OutgoingDraft,
    updated_at: i64,
    operation_id: Option<String>,
}
#[tauri::command]
fn save_outgoing_draft(
    id: String,
    account_key: Option<String>,
    draft: OutgoingDraft,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    if id.trim().is_empty() {
        return Err("Draft ID required".into());
    }
    let db = open_cache(&cache_path(&app_handle)?)?;
    let payload = serde_json::to_string(&draft).map_err(|e| e.to_string())?;
    let changed=db.execute("INSERT INTO outgoing_drafts(id,account_key,payload,updated_at) VALUES(?1,?2,?3,unixepoch()) ON CONFLICT(id) DO UPDATE SET account_key=excluded.account_key,payload=excluded.payload,updated_at=excluded.updated_at WHERE outgoing_drafts.operation_id IS NULL",params![id,account_key,payload]).map_err(|e|e.to_string())?;
    if changed == 0 {
        return Err("Draft is linked to a submission".into());
    }
    Ok(())
}
#[tauri::command(async)]
fn list_outgoing_drafts(app_handle: tauri::AppHandle) -> Result<Vec<StoredDraft>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT id,account_key,payload,updated_at,operation_id FROM outgoing_drafts ORDER BY updated_at DESC,id").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        let (id, account_key, payload, updated_at, operation_id) =
            row.map_err(|e| e.to_string())?;
        result.push(StoredDraft {
            id,
            account_key,
            draft: serde_json::from_str(&payload).map_err(|e| e.to_string())?,
            updated_at,
            operation_id,
        });
    }
    Ok(result)
}
#[tauri::command]
fn discard_outgoing_draft(id: String, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let changed = db
        .execute(
            "DELETE FROM outgoing_drafts WHERE id=?1 AND operation_id IS NULL",
            params![id],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Draft missing or linked to submission".into());
    }
    Ok(())
}

fn pending_outgoing_operations(app: &tauri::AppHandle) -> Result<Vec<String>, String> {
    let db = open_mail_read_cache(&cache_path(app)?)?;
    pending_outgoing_operations_at(&db)
}
fn pending_outgoing_operations_at(db: &Connection) -> Result<Vec<String>, String> {
    let mut stmt=db.prepare("SELECT o.operation_id FROM outgoing_operations o LEFT JOIN outgoing_sync_schedule s USING(operation_id) WHERE (o.status IN ('accepted','append_pending') OR (o.status='synced' AND NOT EXISTS(SELECT 1 FROM sent_links l LEFT JOIN mailbox_epochs e ON e.account=l.account AND e.folder=l.folder WHERE l.operation_id=o.operation_id AND (e.validity IS NULL OR e.validity=l.validity)))) AND coalesce(s.next_attempt,0)<=unixepoch() ORDER BY coalesce(s.next_attempt,0),o.created_at LIMIT 10").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}
fn schedule_outgoing_retry(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    let db = open_cache(&cache_path(app)?)?;
    db.execute("INSERT INTO outgoing_sync_schedule(operation_id,next_attempt,attempts) VALUES(?1,unixepoch()+15,1) ON CONFLICT(operation_id) DO UPDATE SET attempts=attempts+1,next_attempt=unixepoch()+min(3600,15*(1 << min(attempts,8)))",params![id]).map_err(|e|e.to_string())?;
    Ok(())
}
// Upgrade already waiting operations without resetting the backoff for actual
// IMAP failures or re-enabling an ambiguous APPEND.
fn expedite_auto_sent_checks(db: &Connection) -> Result<(), String> {
    db.execute("UPDATE outgoing_sync_schedule SET next_attempt=min(next_attempt,unixepoch()+?1)
        WHERE operation_id IN (SELECT o.operation_id FROM outgoing_operations o JOIN settings s ON s.key='sent-auto-missing:'||o.operation_id
        WHERE o.status='accepted' AND (o.error IS NULL OR o.error LIKE 'IMAP: копия не найдена. Автоматический режим%'))",
        [SENT_AUTO_GRACE_SECS]).map_err(|e|e.to_string())?;
    Ok(())
}
async fn outgoing_sync_worker(app: tauri::AppHandle) {
    if let Err(e)=cache_path(&app).and_then(|path|open_cache(&path)).and_then(|db|expedite_auto_sent_checks(&db)) {
        log::warn!("Sent schedule upgrade: {}",e);
    }
    loop {
        match pending_outgoing_operations(&app) {
            Ok(ids) => {
                for id in ids {
                    if let Err(e) = schedule_outgoing_retry(&app, &id) {
                        log::warn!("Outgoing scheduling: {}", e);
                        continue;
                    }
                    if reconcile_sent_message(id, app.clone()).await.is_err() {
                        log::warn!("Sent reconciliation deferred");
                    }
                }
            }
            Err(e) => log::warn!("Outgoing queue: {}", e),
        }
        let delay = match cache_path(&app).and_then(|path| open_mail_read_cache(&path)) {
            Ok(db) => db.query_row("SELECT min(coalesce(s.next_attempt,0)) FROM outgoing_operations o LEFT JOIN outgoing_sync_schedule s USING(operation_id) WHERE o.status IN ('accepted','append_pending') OR (o.status='synced' AND NOT EXISTS(SELECT 1 FROM sent_links l LEFT JOIN mailbox_epochs e ON e.account=l.account AND e.folder=l.folder WHERE l.operation_id=o.operation_id AND (e.validity IS NULL OR e.validity=l.validity)))", [], |r| r.get::<_,Option<i64>>(0)).ok().flatten().map(|due| {
                let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_secs() as i64).unwrap_or(0);
                due.saturating_sub(now).clamp(1,30) as u64
            }).unwrap_or(30),
            Err(_) => 30,
        };
        tokio::select! {_=outbox::SENT.notified()=>{},_=tokio::time::sleep(Duration::from_secs(delay))=>{}}
    }
}

#[tauri::command]
async fn reconcile_sent_message(
    operation_id: String,
    app_handle: tauri::AppHandle,
) -> Result<String, String> {
    reconcile_sent_message_with_policy(operation_id,app_handle,false).await
}

// Explicit recovery of one already accepted message. Does not change the
// account's saving mode and never enters the SMTP worker.
#[tauri::command]
async fn save_sent_copy(operation_id:String,app_handle:tauri::AppHandle)->Result<String,String>{
    reconcile_sent_message_with_policy(operation_id,app_handle,true).await
}

async fn reconcile_sent_message_with_policy(operation_id:String,app_handle:tauri::AppHandle,allow_append:bool)->Result<String,String>{
    let result=reconcile_sent_message_inner(operation_id.clone(),app_handle.clone(),allow_append).await;
    if let Err(ref error)=result {
        if let Ok(db)=cache_path(&app_handle).and_then(|path|open_cache(&path)){
            let _=db.execute("UPDATE outgoing_operations SET error=?2 WHERE operation_id=?1 AND status IN ('accepted','append_pending')",params![operation_id,format!("IMAP: {error}")]);
        }
        let _=app_handle.emit("outgoing-operation-changed",&operation_id);
    }
    result
}
// A verified location may change after a server resets UIDVALIDITY. Replace
// the old link atomically, but never take a location owned by another operation.
fn link_verified_sent(db:&Connection,id:&str,account:&str,folder:&str,v:u32,u:u32)->Result<(),String>{
    let allowed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM outgoing_operations WHERE operation_id=?1 AND status IN ('accepted','append_pending','synced'))",[id],|r|r.get(0)).map_err(|e|e.to_string())?;
    if !allowed {return Err("SMTP acceptance is not confirmed".into());}
    let current_epoch:Option<u32>={
        use rusqlite::OptionalExtension;
        db.query_row("SELECT validity FROM mailbox_epochs WHERE account=?1 AND folder=?2",params![account,folder],|r|r.get(0)).optional().map_err(|e|e.to_string())?
    };
    if current_epoch.is_some_and(|epoch|epoch!=v) {return Err("UIDVALIDITY changed; retry Sent reconciliation".into());}
    db.execute("UPDATE local_mail SET revision=revision+1 WHERE (account,folder,validity,uid) IN (SELECT account,folder,validity,uid FROM sent_links WHERE operation_id=?1 AND (account,folder,validity,uid)<>(?2,?3,?4,?5))",params![id,account,folder,v,u]).map_err(|e|e.to_string())?;
    let changed = db.execute("INSERT INTO sent_links VALUES(?1,?2,?3,?4,?5) ON CONFLICT(operation_id) DO UPDATE SET account=excluded.account,folder=excluded.folder,validity=excluded.validity,uid=excluded.uid WHERE (sent_links.account,sent_links.folder,sent_links.validity,sent_links.uid)<>(excluded.account,excluded.folder,excluded.validity,excluded.uid)",params![id,account,folder,v,u]).map_err(|e|e.to_string())?;
    if changed != 0 {
    db.execute("UPDATE local_mail SET revision=revision+1 WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,folder,v,u]).map_err(|e|e.to_string())?;
    }
    db.execute("UPDATE outgoing_operations SET status='synced',error=NULL WHERE operation_id=?1 AND status IN ('accepted','append_pending','synced')",[id]).map_err(|e|e.to_string())?;
    db.execute("DELETE FROM settings WHERE key IN (?1,?2)",params![format!("sent-auto-missing:{id}"),format!("sent-warning-dismissed:{id}")]).map_err(|e|e.to_string())?;
    Ok(())
}
// An unspecified setting is automatic; an explicit server-only choice remains
// authoritative. Unknown legacy values fail closed, never enabling APPEND.
fn effective_sent_mode(config: &serde_json::Value) -> &str {
    match config.get("sent_mode").and_then(|v| v.as_str()) {
        None | Some("auto") => "auto",
        Some("client") => "client",
        _ => "server",
    }
}

// Give server-side automatic saving a short opportunity before APPEND.
const SENT_AUTO_GRACE_SECS: i64 = 15;

// Called only after a successful, unambiguous search found no matching copy.
// Persist the first negative observation across restarts. A different folder
// or UIDVALIDITY requires a fresh observation, not an immediate APPEND.
fn auto_sent_append_ready(
    db: &Connection,
    operation_id: &str,
    folder: &str,
    validity: u32,
    now: i64,
) -> Result<bool, String> {
    use rusqlite::OptionalExtension;
    let key = format!("sent-auto-missing:{operation_id}");
    let previous: Option<String> = db.query_row(
        "SELECT payload FROM settings WHERE key=?1", [&key], |r| r.get(0)
    ).optional().map_err(|e| e.to_string())?;
    let first = match previous.as_deref().and_then(|raw| serde_json::from_str::<(String,u32,i64)>(raw).ok()) {
        Some((old_folder, old_validity, first))
            if old_folder == folder && old_validity == validity && first <= now => first,
        _ => {
            let payload = serde_json::to_string(&(folder, validity, now)).map_err(|e| e.to_string())?;
            db.execute("INSERT INTO settings(key,payload) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload", params![key,payload]).map_err(|e| e.to_string())?;
            now
        }
    };
    let deadline = first.saturating_add(SENT_AUTO_GRACE_SECS);
    if now < deadline {
        // Do not let an old exponential backoff postpone the grace-period check.
        db.execute("INSERT INTO outgoing_sync_schedule(operation_id,next_attempt,attempts) VALUES(?1,?2,0) ON CONFLICT(operation_id) DO UPDATE SET next_attempt=min(next_attempt,excluded.next_attempt)",params![operation_id,deadline]).map_err(|e| e.to_string())?;
        return Ok(false);
    }
    Ok(true)
}

fn claim_sent_append(db:&Connection,operation_id:&str)->Result<bool,String>{
    db.execute("UPDATE outgoing_operations SET status='append_pending' WHERE operation_id=?1 AND status='accepted'",[operation_id])
        .map(|n|n==1).map_err(|e|e.to_string())
}
// Keep the original SMTP diagnostic and replace only the last IMAP evidence.
fn record_uncertain_sent_check(db:&Connection,id:&str,found:bool)->Result<(),String>{
    let note=if found {
        "Совпадающая копия найдена. Это не подтверждает приём SMTP; повторная отправка и APPEND заблокированы."
    } else {
        "Совпадающая копия не найдена. Это не доказывает, что письмо не отправлено; повторная отправка заблокирована."
    };
    db.execute("UPDATE outgoing_operations SET error=rtrim(CASE WHEN instr(coalesce(error,''),char(10)||'Проверка IMAP: ')>0 THEN substr(error,1,instr(error,char(10)||'Проверка IMAP: ')-1) ELSE coalesce(error,'SMTP: результат отправки неизвестен') END)||char(10)||'Проверка IMAP: '||?2 WHERE operation_id=?1 AND status='uncertain'",params![id,note]).map_err(|e|e.to_string())?;
    Ok(())
}
async fn reconcile_sent_message_inner(operation_id:String,app_handle:tauri::AppHandle,allow_append:bool)->Result<String,String>{
    use mailparse::MailHeaderMap;
    let path = cache_path(&app_handle)?;
    let (key, raw, status): (String, Vec<u8>, String) = {
        let db = open_cache(&path)?;
        db.query_row(
            "SELECT account_key,raw,status FROM outgoing_operations WHERE operation_id=?1",
            params![operation_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| e.to_string())?
    };
    if matches!(status.as_str(), "queued" | "sending" | "failed") {
        return Ok(status);
    }
    // A manually requested lookup can provide evidence for an ambiguous SMTP
    // attempt, but a Sent copy alone is not proof of SMTP acceptance.
    if status=="uncertain" && allow_append { return Ok(status); }
    if !matches!(status.as_str(), "accepted" | "synced" | "append_pending" | "uncertain") {
        return Err("Operation cannot be reconciled".into());
    }
    let (host, port, login): (String, u16, String) =
        serde_json::from_str(key.strip_prefix("smtp:").ok_or("Invalid account key")?)
            .map_err(|e| e.to_string())?;
    let password = load_password(login.clone())?.ok_or("IMAP password missing")?;
    let message_id = mailparse::parse_mail(&raw)
        .map_err(|e| e.to_string())?
        .headers
        .get_first_value("Message-ID")
        .ok_or("Message-ID missing")?;
    if message_id.is_empty() || message_id.contains(['\r', '\n', '"', '\\']) {
        return Err("Invalid Message-ID".into());
    }
    let (sent_folder, save_mode): (Option<String>, String) = {
        let db = open_cache(&path)?;
        let config: String = db
            .query_row(
                "SELECT payload FROM settings WHERE key=?1",
                params![key],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let config: serde_json::Value = serde_json::from_str(&config).map_err(|e| e.to_string())?;
        (
            config
                .get("sent_folder")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            effective_sent_mode(&config).to_owned(),
        )
    };
    let mut appended=false;
    let mut waiting_for_auto=false;
    let found=tokio::time::timeout(Duration::from_secs(60),async {
    let _slot=mail_sync::permit(&serde_json::json!([host,port,login]).to_string(),mail_sync::Lane::Maintenance).await?;
        let tcp=TcpStream::connect((host.as_str(),port)).await.map_err(|e|e.to_string())?;
        let tls=TlsConnector::new().connect(host.as_str(),tcp.compat()).await.map_err(|e|e.to_string())?;
        let mut session=Client::new(tls).login(&login,&password).await.map_err(|(e,_)|e.to_string())?;
        let mut sent=Vec::new();
        let mut fallback_sent=Vec::new();
        {
            let mut names=session.list(Some(""),Some("*")).await.map_err(|e|e.to_string())?;
            while let Some(name)=names.try_next().await.map_err(|e|e.to_string())?{
                let attrs:Vec<String>=name.attributes().iter().map(|a|format!("{:?}",a).to_lowercase()).collect();
                if attrs.iter().any(|a|a.contains("noselect")){continue;}
                if attrs.iter().any(|a|a.contains("trash")||a.contains("junk")){continue;}
                if sent_folder.as_deref().map_or_else(||attrs.iter().any(|a|matches!(a.as_str(),"sent"|"\\sent"|r#"extension("\\sent")"#|r#"extension("sent")"#)),|folder|folder==name.name()){sent.push(name.name().to_string());}
                if matches!(name.name().to_lowercase().as_str(),"sent"|"sent items"|"sent messages"|"inbox.sent"|"inbox/sent"){fallback_sent.push(name.name().to_string());}
            }
        }
        if sent.is_empty() && sent_folder.is_none() && fallback_sent.len()==1 {sent=fallback_sent;}
        if sent.len()!=1{let _=session.logout().await;return Err("Не удалось однозначно определить папку отправленных IMAP. Выберите серверную папку в настройках SMTP.".to_string());}
        let validity=session.examine(&sent[0]).await.map_err(|e|e.to_string())?.uid_validity.ok_or("Missing UIDVALIDITY")?;
        let (original,_)=mailparse::parse_headers(&raw).map_err(|e|e.to_string())?;
        // Verify again on the same connection immediately after a successful APPEND.
        // A second pass is search-only, even if the server has not indexed the copy yet.
        let exact=loop {
        let ids=session.uid_search(format!("HEADER Message-ID \"{}\"",message_id)).await.map_err(|e|e.to_string())?;
        let mut exact=None;
        let mut conflicting_id=false;
        for uid in ids {
            let mut inspected=false;
            let mut headers=session.uid_fetch(uid.to_string(),"(BODY.PEEK[HEADER])").await.map_err(|e|e.to_string())?;
            while let Some(item)=headers.try_next().await.map_err(|e|e.to_string())?{
                if let Some(raw)=item.header(){
                    let (fields,_)=mailparse::parse_headers(raw).map_err(|e|e.to_string())?;
                    inspected=true;
                    if ["Message-ID","From","Date","Subject","To"].iter().all(|k|fields.get_first_value(k)==original.get_first_value(k)){
                       if exact.replace(uid).is_some(){return Err("Ambiguous Sent match".into())}
                    } else if fields.get_first_value("Message-ID").as_deref()==Some(message_id.as_str()){
                        conflicting_id=true;
                    }
                }
            }
            if !inspected {return Err("Не удалось проверить найденную серверную копию; APPEND не выполнялся".into());}
        }
        if conflicting_id {
            return Err("Найдено письмо с тем же Message-ID, но отличающимися заголовками; APPEND заблокирован до проверки".into());
        }
        if exact.is_none() && !appended && status=="accepted" && (save_mode=="client" || save_mode=="auto" || allow_append) {
            let claimed={
                let db=open_cache(&path)?;
                let ready = if allow_append || save_mode=="client" {
                    true
                } else {
                    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                    auto_sent_append_ready(&db,&operation_id,&sent[0],validity,now)?
                };
                if !ready { waiting_for_auto=true; }
                ready && claim_sent_append(&db,&operation_id)?
            };
            if claimed {
                if let Err(e)=session.append(&sent[0],Some("(\\Seen)"),None,&raw).await {
                    let db=open_cache(&path)?;
                    db.execute("UPDATE outgoing_operations SET error=?2 WHERE operation_id=?1",params![operation_id,e.to_string()]).map_err(|e|e.to_string())?;
                    return Err(e.to_string());
                }
                appended=true;
                let _=app_handle.emit("outgoing-operation-changed",&operation_id);
                let refreshed=session.examine(&sent[0]).await.map_err(|e|e.to_string())?.uid_validity.ok_or("Missing UIDVALIDITY")?;
                if refreshed!=validity {return Err("UIDVALIDITY changed after APPEND; retry Sent reconciliation".into());}
                continue;
            }
        }
        break exact;
        };
        let _=session.logout().await;
        Ok::<_,String>(exact.map(|u|(sent[0].clone(),validity,u)))
    }).await.map_err(|_|"IMAP reconciliation timed out".to_string())??;
    if status=="uncertain" {
        let db=open_cache(&path)?;
        record_uncertain_sent_check(&db,&operation_id,found.is_some())?;
        let _=app_handle.emit("outgoing-operation-changed",&operation_id);
        return Ok(status);
    }
    if let Some((folder, v, u)) = found {
        let mut db = open_cache(&path)?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let account = key.strip_prefix("smtp:").ok_or("Invalid account")?;
        link_verified_sent(&tx,&operation_id,account,&folder,v,u)?;
        tx.commit().map_err(|e| e.to_string())?;
        local::publish(&db, &app_handle, account, &folder, v, u, "sent")?;
        let _ = app_handle.emit("outgoing-operation-changed", &operation_id);
        Ok("synced".into())
    } else {
        let db = open_cache(&path)?;
        db.execute("UPDATE outgoing_operations SET error=?2 WHERE operation_id=?1 AND status IN ('accepted','append_pending')",params![operation_id,if waiting_for_auto {None} else if appended {Some("IMAP: сервер принял копию через APPEND; ожидается сверка Message-ID")} else if status=="append_pending" {Some("IMAP: результат предыдущего APPEND ожидает сверки; повторное сохранение заблокировано")} else if save_mode=="client" || allow_append {Some("IMAP: копия пока не подтверждена; проверьте статус")} else if save_mode=="auto" {Some("IMAP: копия не найдена после автоматической проверки; ожидается повторная сверка.")} else {Some("IMAP: копия не найдена в папке отправленных. Выбран режим «Почтовый сервер сохраняет сам». Выберите автоматический режим или сохранение клиентом в настройках SMTP.")}]).map_err(|e|e.to_string())?;
        let _=app_handle.emit("outgoing-operation-changed",&operation_id);
        db.query_row(
            "SELECT status FROM outgoing_operations WHERE operation_id=?1",
            params![operation_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct OutgoingAttachment {
    name: String,
    mime: String,
    bytes: Vec<u8>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct OutgoingDraft {
    #[serde(default)]
    attachments: Vec<OutgoingAttachment>,
    to: Vec<String>,
    cc: Vec<String>,
    bcc: Vec<String>,
    subject: String,
    body: String,
    #[serde(default)]
    html: Option<String>,
    #[serde(default)]
    signature_id: Option<String>,
    in_reply_to: Option<String>,
    references: Option<String>,
}
fn build_outgoing(from: &str, draft: OutgoingDraft) -> Result<lettre::Message, String> {
    use lettre::message::{Mailbox, header::ContentType};
    let parse = |s: &str| s.parse::<Mailbox>().map_err(|e| e.to_string());
    if draft.to.is_empty() {
        return Err("Recipient required".into());
    }
    let mut builder = lettre::Message::builder()
        .from(parse(from)?)
        .subject(draft.subject)
        .message_id(None);
    for address in draft.to {
        builder = builder.to(parse(&address)?);
    }
    for address in draft.cc {
        builder = builder.cc(parse(&address)?);
    }
    for address in draft.bcc {
        builder = builder.bcc(parse(&address)?);
    }
    if let Some(value) = draft.in_reply_to.filter(|v| !v.trim().is_empty()) {
        if value.contains(['\r', '\n']) {
            return Err("Invalid In-Reply-To".into());
        }
        builder = builder.in_reply_to(value);
    }
    if let Some(value) = draft.references.filter(|v| !v.trim().is_empty()) {
        if value.contains(['\r', '\n']) {
            return Err("Invalid References".into());
        }
        builder = builder.references(value);
    }
    use lettre::message::{Attachment, MultiPart, SinglePart};
    let html = draft
        .html
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(stage3::sanitize_html);
    let body_part = match html {
        Some(html) => MultiPart::alternative()
            .singlepart(SinglePart::plain(draft.body.clone()))
            .singlepart(SinglePart::html(html)),
        None => {
            if draft.attachments.is_empty() {
                return builder
                    .header(ContentType::TEXT_PLAIN)
                    .body(draft.body)
                    .map_err(|e| e.to_string());
            }
            MultiPart::mixed().singlepart(SinglePart::plain(draft.body))
        }
    };
    if draft.attachments.is_empty() {
        return builder.multipart(body_part).map_err(|e| e.to_string());
    }
    let mut total = 0usize;
    let mut multipart = MultiPart::mixed().multipart(body_part);
    for file in draft.attachments {
        total = total
            .checked_add(file.bytes.len())
            .ok_or("Attachment size overflow")?;
        if total > 16 * 1024 * 1024
            || file.name.is_empty()
            || file.name.contains(['\r', '\n', '/', '\\'])
        {
            return Err("Invalid attachment or total size exceeds 16 MiB".into());
        }
        let mime = ContentType::parse(&file.mime)
            .unwrap_or_else(|_| ContentType::parse("application/octet-stream").unwrap());
        multipart = multipart.singlepart(Attachment::new(file.name).body(file.bytes, mime));
    }
    builder.multipart(multipart).map_err(|e| e.to_string())
}

/// Adds the selected signature once to HTML and plain-text parts.
fn append_signature(draft: &mut OutgoingDraft, sig_html: &str, sig_text: &str) {
    let sig_html = stage3::sanitize_html(sig_html);
    let sig_text = sig_text.trim();
    if draft.html.is_some() {
        let html = draft.html.take().unwrap_or_default();
        let already = html.contains("data-barabachka-signature=\"true\"");
        if !sig_html.trim().is_empty() && !already {
            draft.html = Some(format!(
                "{}<div data-barabachka-signature=\"true\"><br>-- <br>{}</div>",
                html, sig_html
            ));
        } else {
            draft.html = Some(html);
        }
        if !sig_text.is_empty() && !draft.body.trim_end().ends_with(sig_text) {
            draft.body = format!("{}\n\n-- \n{}", draft.body.trim_end(), sig_text);
        }
    } else if !sig_text.is_empty() && !draft.body.trim_end().ends_with(sig_text) {
        draft.body = format!("{}\n\n-- \n{}", draft.body.trim_end(), sig_text);
    }
}

#[tauri::command]
async fn send_smtp_message(
    account_key: String,
    operation_id: String,
    draft: OutgoingDraft,
    draft_id: String,
    app_handle: tauri::AppHandle,
) -> Result<SubmissionResult, String> {
    use rusqlite::OptionalExtension;
    let result=tokio::task::spawn_blocking(move || -> Result<SubmissionResult,String> {
        let path=cache_path(&app_handle)?;
        let db=open_cache(&path)?;
        let existing:Option<String>=db.query_row("SELECT status FROM outgoing_operations WHERE operation_id=?1",params![operation_id],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        if let Some(status)=existing {return Ok(SubmissionResult{operation_id,status});}
        let raw_config:String=db.query_row("SELECT payload FROM settings WHERE key=?1",params![account_key],|r|r.get(0)).map_err(|_|"SMTP settings missing".to_string())?;
        let config:SmtpConfig=serde_json::from_str(&raw_config).map_err(|e|e.to_string())?;
        local::trace(&operation_id,"outbox_start");
        let payload=serde_json::to_string(&draft).map_err(|e|e.to_string())?;
        let mut draft=draft;
        let name=config.display_name.trim();
        if name.contains(['\r','\n']) {return Err("Invalid sender name".into());}
        let address:lettre::Address=config.login.parse::<lettre::Address>().map_err(|e|e.to_string())?;
        let from=lettre::message::Mailbox::new(if name.is_empty(){None}else{Some(name.to_owned())},address);
        match draft.signature_id.as_deref() {
            Some("") => {}
            Some(signature_id) => {
                let row: Option<(String,String)> = db
                    .query_row(
                        "SELECT body_html,body_text FROM signatures WHERE id=?1 AND account=?2",
                        params![signature_id, account_key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?;
                let Some((sig_html, sig_text)) = row else {
                    return Err("Выбранная подпись не найдена. Выберите подпись заново.".into());
                };
                append_signature(&mut draft, &sig_html, &sig_text);
            }
            None => {
                let signature=config.signature.trim();
                if draft.html.is_none() && !signature.is_empty() && !draft.body.trim_end().ends_with(signature) {
                    draft.body=format!("{}\n\n-- \n{}",draft.body.trim_end(),signature);
                }
            }
        }
        let message=build_outgoing(&from.to_string(),draft)?;
        let raw=message.formatted();
        db.execute_batch("BEGIN IMMEDIATE").map_err(|e|e.to_string())?;
        {
            let id=&draft_id;
            if id.trim().is_empty(){return Err("Draft ID required".into());}
            let linked:Option<String>=db.query_row("SELECT operation_id FROM outgoing_drafts WHERE id=?1",params![id],|r|r.get::<_,Option<String>>(0)).optional().map_err(|e|e.to_string())?.flatten();
            if let Some(linked)=linked{
                let status:String=db.query_row("SELECT status FROM outgoing_operations WHERE operation_id=?1",params![linked],|r|r.get(0)).map_err(|e|e.to_string())?;
                db.execute_batch("ROLLBACK").map_err(|e|e.to_string())?;
                return Ok(SubmissionResult{operation_id:linked,status});
            }
            db.execute("INSERT INTO outgoing_drafts(id,account_key,payload,updated_at,operation_id) VALUES(?1,?2,?3,unixepoch(),?4) ON CONFLICT(id) DO UPDATE SET account_key=excluded.account_key,payload=excluded.payload,updated_at=excluded.updated_at,operation_id=excluded.operation_id WHERE outgoing_drafts.operation_id IS NULL",params![id,account_key,payload,operation_id]).map_err(|e|e.to_string())?;
        }
        outbox::save(&db,&operation_id,&account_key,&message,&raw)?;
        db.execute_batch("COMMIT").map_err(|e|e.to_string())?;
        local::trace(&operation_id,"outbox_commit");
        let _=app_handle.emit("outgoing-operation-changed",&operation_id);
        outbox::READY.notify_one();
        Ok(SubmissionResult{operation_id,status:"queued".into()})
    }).await.map_err(|e|e.to_string())??;
    Ok(result)
}

#[tauri::command]
fn store_smtp_password(account_key: String, password: String) -> Result<(), String> {
    secrets::KeychainStore.set("Barabachka.SMTP", &account_key, &password)
}
#[tauri::command]
fn load_smtp_password(account_key: String) -> Result<Option<String>, String> {
    secrets::KeychainStore.get("Barabachka.SMTP", &account_key)
}

#[derive(Serialize)]
struct DadataKeyStatus {
    configured: bool,
}

#[tauri::command(async)]
async fn dadata_key_status(app_handle: tauri::AppHandle) -> Result<DadataKeyStatus, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let store = secrets::KeychainStore;
    let configured = secrets::read_dadata_token(&db, &store)?.is_some();
    Ok(DadataKeyStatus { configured })
}

#[tauri::command(async)]
async fn save_dadata_key(token: String, app_handle: tauri::AppHandle) -> Result<(), String> {
    use secrets::SecretStore;
    let token = secrets::validate_dadata_token(&token)?;
    let db = open_cache(&cache_path(&app_handle)?)?;
    let store = secrets::KeychainStore;
    // Never leave a legacy SQLite copy behind when replacing the key.
    secrets::migrate_dadata_token(&db, &store)?;
    store.set(secrets::DADATA_SERVICE, secrets::DADATA_ACCOUNT, &token)?;
    let read_back = store.get(secrets::DADATA_SERVICE, secrets::DADATA_ACCOUNT)?;
    if read_back.as_deref() != Some(token.as_str()) {
        return Err("Не удалось проверить сохранение ключа DaData в Keychain".into());
    }
    db.execute(
        "DELETE FROM settings WHERE key=?1",
        params![secrets::DADATA_SETTING_KEY],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command(async)]
async fn clear_dadata_key(app_handle: tauri::AppHandle) -> Result<(), String> {
    use secrets::SecretStore;
    let db = open_cache(&cache_path(&app_handle)?)?;
    let store = secrets::KeychainStore;
    secrets::migrate_dadata_token(&db, &store)?;
    store.delete(secrets::DADATA_SERVICE, secrets::DADATA_ACCOUNT)?;
    db.execute(
        "DELETE FROM settings WHERE key=?1",
        params![secrets::DADATA_SETTING_KEY],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(serde::Deserialize)]
struct SmtpConfig {
    host: String,
    port: u16,
    login: String,
    security: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    signature: String,
}
fn smtp_transport(config: &SmtpConfig, password: String) -> Result<lettre::SmtpTransport, String> {
    use lettre::transport::smtp::authentication::Credentials;
    let builder = match config.security.as_str() {
        "tls" => lettre::SmtpTransport::relay(&config.host),
        "starttls" => lettre::SmtpTransport::starttls_relay(&config.host),
        _ => return Err("SMTP requires TLS or STARTTLS".into()),
    }
    .map_err(|e| e.to_string())?;
    if config.port == 0 || config.login.trim().is_empty() {
        return Err("Invalid SMTP port or login".into());
    }
    Ok(builder
        .port(config.port)
        .credentials(Credentials::new(config.login.clone(), password))
        .timeout(Some(std::time::Duration::from_secs(30)))
        .build())
}
#[tauri::command]
async fn test_smtp_connection(config: SmtpConfig, password: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let transport = smtp_transport(&config, password)?;
        if transport.test_connection().map_err(|e| e.to_string())? {
            Ok(())
        } else {
            Err("SMTP connection test failed".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

use async_imap::Client;
use async_native_tls::TlsConnector;
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncReadCompatExt;

#[tauri::command]
async fn test_imap_connection(
    host: String,
    port: u16,
    login: String,
    password: String,
) -> Result<String, String> {
    // 1. Устанавливаем TCP-соединение
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp_stream = match TcpStream::connect((host.as_str(), port)).await {
        Ok(stream) => stream,
        Err(e) => {
            return Err(format!(
                "Ошибка сети: не удалось подключиться к {}:{}. {}",
                host, port, e
            ));
        }
    };

    // 2. СРАЗУ конвертируем поток для совместимости
    let compat_stream = tcp_stream.compat();

    // 3. Теперь передаем конвертированный поток в TLS
    let tls = TlsConnector::new();
    let tls_stream = match tls.connect(host.as_str(), compat_stream).await {
        Ok(stream) => stream,
        Err(e) => return Err(format!("Ошибка TLS: {}", e)),
    };

    // 4. Создаем клиент и логинимся
    let client = Client::new(tls_stream);

    match client.login(&login, &password).await {
        Ok(mut session) => {
            // session — это аутентифицированная сессия, у неё есть метод logout()
            let _ = session.logout().await;
            Ok("Успешное подключение! Логин и пароль верны.".to_string())
        }
        Err((e, _)) => Err(format!(
            "Ошибка авторизации: неверный логин или пароль. Детали: {}",
            e
        )),
    }
}

// Empty archive passes are increasingly expensive as the database grows.
 // Keep the normal 10-second throttle under load; back off only after an empty pass.
static MIME_ANALYSIS_WAKE: std::sync::LazyLock<tokio::sync::Notify> = std::sync::LazyLock::new(tokio::sync::Notify::new);
static DOCUMENT_ANALYSIS_WAKE: std::sync::LazyLock<tokio::sync::Notify> = std::sync::LazyLock::new(tokio::sync::Notify::new);

fn next_analysis_delay(previous:u64,work_or_deferred:bool)->u64 {
    if work_or_deferred {10} else {previous.saturating_mul(2).clamp(10,60)}
}

async fn wait_analysis(delay:u64,wake:&tokio::sync::Notify){
    // Even bursts of new originals must not cause unbounded CPU loops.
    tokio::time::sleep(Duration::from_secs(10)).await;
    if delay>10 {
        tokio::select! {
            _=wake.notified()=>{},
            _=tokio::time::sleep(Duration::from_secs(delay-10))=>{}
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Listener::default())
        .setup(|app| {
            let path = cache_path(app.handle()).map_err(std::io::Error::other)?;
            let profile = storage_backup::ProfileState::acquire(&path).map_err(std::io::Error::other)?;
            if let Err(error) = storage_backup::apply_pending(&path) {
                log::warn!("Restore not applied: {}", error);
                if !path.is_file() { return Err(std::io::Error::other(error).into()); }
                profile.set_restore_error(Some(error));
            }
            app.manage(profile);
            let document_path = path.clone();
            eprintln!("[startup] Opening local database: {}", path.display());
            {
                let db = open_cache(&path).map_err(|error| {
                    eprintln!("[startup] Database initialization failed: {error}");
                    std::io::Error::other(error)
                })?;
                eprintln!("[startup] Database initialized successfully");
                if let Err(e) = secrets::migrate_dadata_token(&db, &secrets::KeychainStore) {
                    log::warn!("DaData Keychain migration: {}", e);
                }
                if let Ok(resource_dir) = app.path().resource_dir() {
                    let _ = db.execute(
                        "INSERT OR REPLACE INTO settings(key,payload) VALUES('ocr-resource-dir',?1)",
                        [resource_dir.to_string_lossy().to_string()],
                    );
                }
            }
            eprintln!("[startup] Recovering outgoing queue");
            outbox::startup(&path).map_err(std::io::Error::other)?;
            eprintln!("[startup] Starting background workers");
            tauri::async_runtime::spawn(outbox::worker(app.handle().clone()));
            tauri::async_runtime::spawn(outgoing_sync_worker(app.handle().clone()));
            tauri::async_runtime::spawn(mail_move_worker(app.handle().clone()));
            tauri::async_runtime::spawn(stage3::rules_worker(app.handle().clone()));
            tauri::async_runtime::spawn(crm::extraction_worker(app.handle().clone()));
            tauri::async_runtime::spawn(async move {
                let mut delay=10;
                loop {
                    let p = path.clone();
                    let active = tokio::task::spawn_blocking(move || {
                        let Some(_batch)=mail_sync::try_background_analysis() else { return true; };
                        let _timing=performance::time("background_mime_pass");
                        match process_selected_folders(&p) {
                            Ok(changed)=>changed,
                            Err(e)=>{log::warn!("Background MIME: {}", e);true}
                        }
                    }).await.unwrap_or(true);
                    delay=next_analysis_delay(delay,active);
                    wait_analysis(delay,&MIME_ANALYSIS_WAKE).await;
                }
            });
            // Separate single-worker document extraction from the MIME/IMAP work loop.
            // CPU-heavy document parsers must not stall processing newly synchronized messages.
            let document_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut delay=10;
                loop {
                    let p = document_path.clone();
                    let worker_app = document_app.clone();
                    let active = tokio::task::spawn_blocking(move || {
                        let Some(_batch)=mail_sync::try_background_analysis() else { return true; };
                        let _timing=performance::time("background_document_pass");
                        match open_cache(&p) {
                        Ok(mut db) => {
                            let before=db.total_changes();
                            if let Err(e) = document_extraction::process_selected(&mut db) {
                                log::warn!("Document extraction: {}", e);
                                return true;
                            }
                            if !mail_sync::background_yield() {
                                if let Err(e) = document_extraction::recover_cached_invoices(&mut db) {
                                    log::warn!("Cached invoice recovery: {}", e);
                                }
                            }
                            if !mail_sync::background_yield() {
                                if let Err(e) = ocr::process_selected(&mut db) {
                                    log::warn!("Local OCR: {}", e);
                                }
                            }
                            if !mail_sync::background_yield() {
                                if let Err(e) = document_intel::process_selected(&mut db) {
                                    log::warn!("Document intelligence: {}", e);
                                }
                            }
                            if !mail_sync::background_yield() {
                                if let Err(e) = commercial_memory::process_selected(&mut db) {
                                    log::warn!("Commercial memory: {}", e);
                                }
                            }
                            if mail_sync::background_yield() { return true; }
                            match identification::resolve_clients(&db) {
                                Ok(addresses) if !addresses.is_empty() => { let _ = worker_app.emit("crm-client-resolved", addresses); }
                                Ok(_) => {},
                                Err(e) => {log::warn!("Client resolution: {}", e);return true;}
                            }
                            // Refresh derived relationships only after other
                            // archive work has settled; never compete with MIME
                            // processing or interactive mail operations.
                            if db.total_changes()==before && !mail_sync::background_yield() {
                                if let Err(e)=commercial::refresh_proposal_projection(&mut db) {
                                    log::warn!("Commercial links: {}",e);
                                }
                                if !mail_sync::background_yield() {
                                    if let Err(e)=commercial::refresh_sales_digest(&mut db) {log::warn!("Sales digest: {}",e);}
                                    if let Err(e)=control::refresh_used_control(&db,&p) {
                                        log::warn!("Control snapshot: {}",e);
                                    }
                                }
                            }
                            db.total_changes()!=before
                        }
                        Err(e) => {log::warn!("Document cache: {}", e);true}
                        }
                    }).await.unwrap_or(true);
                    delay=next_analysis_delay(delay,active);
                    wait_analysis(delay,&DOCUMENT_ANALYSIS_WAKE).await;
                }
            });
            // Opt-in offline archive: only folders explicitly set to commercial mode are scanned;
            // remote jobs are fetched with bounded batch/backoff using stored account passwords.
            let archive_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    if mail_sync::background_yield() { continue; }
                    let Ok(path) = cache_path(&archive_app) else { continue; };
                    let scan_path=path.clone();
                    let jobs=tokio::task::spawn_blocking(move||->Result<Vec<document_archive::ArchiveJob>,String>{
                        let Some(_batch)=mail_sync::try_background_analysis() else{return Ok(Vec::new());};
                        let db=open_cache(&scan_path)?;
                        document_archive::recover_stale_running_jobs(&db)?;
                        document_archive::scan_and_archive_local(&db,mail_sync::background_yield)?;
                        if mail_sync::background_yield(){return Ok(Vec::new());}
                        document_archive::pending_remote_jobs(&db,1)
                    }).await;
                    let jobs=match jobs{
                        Ok(Ok(jobs))=>jobs,
                        Ok(Err(error))=>{log::warn!("Archive scan: {}",error);continue;},
                        Err(error)=>{log::warn!("Archive worker: {}",error);continue;},
                    };
                    for job in jobs {
                        let Ok(account) = serde_json::from_str::<serde_json::Value>(&job.account) else { continue; };
                        let host = account.get(0).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let port = account.get(1).and_then(|v| v.as_u64()).unwrap_or(993) as u16;
                        let login = account.get(2).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let password = load_password(login.clone()).ok().flatten().unwrap_or_default();
                        if host.is_empty() || login.is_empty() || password.is_empty() { continue; }
                        // Claim before network I/O; complete_job accepts only running jobs.
                        let claimed = match open_cache(&path) {
                            Ok(db) => match document_archive::claim_job(&db, job.id) {
                                Ok(value) => value,
                                Err(e) => { log::warn!("Archive claim failed: {}",e); false }
                            },
                            Err(e) => { log::warn!("Archive cache unavailable: {}",e); false }
                        };
                        if !claimed { continue; }
                        let content = match tokio::time::timeout(Duration::from_secs(120), fetch_remote_attachment_bytes(&host, port, &login, &password, &job.folder, job.validity, job.uid, &job.section, &job.encoding)).await {
                            Ok(result) => result,
                            Err(_) => Err("Archive download timed out".into()),
                        };
                        if let Ok(mut db) = open_cache(&path) {
                            match content {
                                Ok(bytes) => {
                                    if let Err(error) = document_archive::complete_job(&mut db, &job, &bytes) {
                                        log::warn!("Archive completion failed: {}",error);
                                        let _ = document_archive::fail_job(&db,job.id,&error);
                                    }
                                }
                                Err(error) => { let _ = document_archive::fail_job(&db, job.id, &error); }
                            }
                        }
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            crm_link_contact,
            crm_invoice_mail,
            crm_contact,
            crm::entities::crm_add_note,
            crm::assignment::crm_apply_assignment_rule,
            crm::entities::crm_archive_contact,
            crm::entities::crm_archive_organization,
            crm::crm_confirm_proposal,
            crm::entities::crm_contact_card,
            crm::entities::crm_contact_detail,
            crm::entities::crm_contact_history_page,
            crm::entities::crm_create_contact,
            crm::entities::crm_create_organization,
            crm::dadata::crm_dadata_apply,
            crm::dadata::crm_dadata_suggest,
            crm::assignment::crm_delete_assignment_rule,
            crm::entities::crm_delete_branch,
            crm::entities::crm_delete_note,
            crm::merge::crm_duplicate_pairs,
            crm::crm_extraction_status,
            crm::entities::crm_link_contact_organization,
            crm::assignment::crm_list_assignment_rules,
            crm::entities::crm_list_contacts,
            crm::assignment::crm_list_managers,
            crm::entities::crm_list_organizations,
            crm::crm_list_proposals,
            crm::crm_list_review_items,
            crm::crm_resolve_review_item,
            crm::merge::crm_merge_entities,
            crm::merge::crm_merge_preview,
            crm::entities::crm_organization_detail,
            crm::entities::crm_organization_history_page,
            crm::assignment::crm_preview_assignment_rule,
            crm::crm_process_batch,
            crm::assignment::crm_save_assignment_rule,
            crm::entities::crm_save_branch,
            crm::assignment::crm_save_manager,
            crm::assignment::crm_set_assignment_exclusion,
            crm::crm_set_extraction_paused,
            crm::assignment::crm_set_organization_manager,
            crm::entities::crm_unlink_contact_organization,
            crm::entities::crm_update_contact,
            crm::entities::crm_update_note,
            crm::entities::crm_update_organization,
            outgoing_draft_submission,
            local_sent_messages,
            list_outgoing_operations,
            dismiss_sent_warnings,
            restore_sent_warning,
            outgoing_operation_status,
            save_outgoing_draft,
            list_outgoing_drafts,
            discard_outgoing_draft,
            reconcile_sent_message,
            save_sent_copy,
            send_smtp_message,
            store_smtp_password,
            load_smtp_password,
            dadata_key_status,
            save_dadata_key,
            clear_dadata_key,
            test_smtp_connection,
            test_imap_connection,
            start_listening,
            prioritize_mail_folder,
            clear_priority_mail_folder,
            stop_listening,
            list_folders,
            read_email,
            prepare_client_documents,
            prioritize_mail_text,
            hydrate_mail,
            mark_read,
            mark_unread,
            mark_answered,
            load_layout,
            save_layout,
            load_setting,
            save_setting,
            cached_sync_progress,
            cached_mail,
            cached_mail_page,
            cached_mail_counts,
            cached_inbox_page,
            cached_mail_thread,
            cached_mail_segments,
            cached_folders,
            store_password,
            load_password,
            forget_password,
            cache_flags,
            backup_cache,
            storage_backup::storage_backup_status,
            storage_backup::storage_prepare_restore,
            storage_backup::storage_cancel_restore,
            storage_backup::storage_delete_backup,
            search_cache,
            search_cache_page,
            contact_history_page,
            contact_history_attachments,
            mark_star,
            local::enqueue_mail_move,
            local::mail_move_recovery_status,
            list_attachments,
            export_local_sent_attachment,
            preview_local_sent_attachment,
            preview_attachment_bytes,
            export_attachment,
            export_remote_attachment,
            storage_usage,
            storage_diagnostics,
            performance::performance_snapshot,
            compact_storage,
            reclaim_storage,
            search::recipient_suggestions_cmd,
            ai::ai_status,
            ai::ai_draft_reply,
            ai::ai_search_mail,
            ai::ai_search_history_list,
            ai::ai_search_history_delete,
            ai::ai_search_history_clear,
            ai::ai_analyze_mail,
            ai::ai_edit_draft,
            ai::ai_usage_summary,
            ai::ai_preferences,
            ai::ai_save_preferences,
            ai::ai_connections,
            ai::ai_add_connection,
            ai::ai_connection_key_status,
            ai::ai_connection_save_key,
            ai::ai_connection_clear_key,
            ai::ai_connection_catalog,
            ai::zveno_key_status,
            ai::save_zveno_key,
            ai::clear_zveno_key,
            ocr::ocr_document_pages,
            ocr::ocr_attachment_state,
            document_intel::document_intel_get,
            document_intel::document_intel_review,
            document_intel::document_intel_reanalyze,
            document_archive::document_archive_verify,
            commercial::commercial_read_model,
            commercial::commercial_coverage,
            commercial::commercial_analytics,
            commercial::commercial_sales_opportunities,
            commercial::commercial_sales_strategy,
            commercial::commercial_public_regions,
            commercial::commercial_public_search,
            commercial::commercial_product_buyers,
            payments::payment_import_suppliers,
            payments::payment_import_xlsx,
            payments::payment_review_page,
            payments::payment_link_candidates,
            payments::payment_change_link,
            payments::payment_correct_xlsx,
            payments::payment_correction_history,
            payments::payment_link_history,
            commercial::commercial_analytics_drilldown,
            commercial::commercial_ai_report,
            control::control_list,
            control::control_update,
            control::control_link_decision,
            control::control_ai_analyze,
            control::control_task_obligations,
            counterparty::counterparty_get_report,
            counterparty::counterparty_check,
            customer::customer_profile,
            customer::customer_profile_kind,
            customer::customer_set_profile_kind,
            customer::customer_mail_context,
            customer::customer_context_payment,
            send_preflight::check_draft_invoice,
            customer::customer_ai_summary,
            customer::customer_memory_refresh,
            equipment::equipment_list,
            equipment::equipment_set_group,
            equipment::equipment_request_history,
            equipment::equipment_ai_report,
            tasks::tasks_list,
            tasks::tasks_save,
            tasks::tasks_action,
            tasks::tasks_summary,
            tasks::tasks_source,
            tasks::tasks_mail_seed,
            document_archive::document_archive_status,
            document_archive::document_archive_for_message,
            document_archive::document_archive_read,
            ocr::ocr_review_page,
            stage3::list_labels,
            stage3::save_label,
            stage3::delete_label,
            stage3::ensure_urgent_label,
            stage3::label_mail_counts,
            stage3::labels_for_mails,
            stage3::set_mail_labels,
            stage3::list_templates,
            stage3::save_template,
            stage3::list_signatures,
            stage3::save_signature,
            stage3::delete_signature,
            stage3::list_rules,
            stage3::save_rule,
            stage3::delete_rule,
            stage3::preview_rule,
            stage3::apply_rules,
            stage3::create_imap_folder,
            stage3::rename_imap_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
use futures_util::TryStreamExt;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::Duration,
};
use tauri::Manager;
use tauri::async_runtime::JoinHandle;
use tauri::{Emitter, State};

#[derive(Default)]
struct Listener(
    Mutex<HashMap<String, JoinHandle<()>>>,
    mail_sync::ArchivePool,
);

#[derive(Clone, Serialize, Deserialize)]
struct Incoming {
    #[serde(default)]
    local_id: i64,
    // Omitted on ordinary live headers; a page read supplies either a name or null.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manager_name: Option<Option<String>>,
    #[serde(default)]
    revision: i64,
    #[serde(default)]
    local_folder: Option<String>,
    #[serde(default)]
    sync_status: Option<String>,
    #[serde(default)]
    outgoing_id: Option<String>,
    #[serde(default)]
    trace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    #[serde(default)]
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    #[serde(default)]
    reply_to: Vec<String>,
    #[serde(default)]
    thread_metadata_indexed: bool,
    #[serde(default)]
    thread_metadata_version: u8,
    #[serde(default)]
    references: String,
    #[serde(default)]
    message_id: String,
    #[serde(default)]
    in_reply_to: String,
    #[serde(default)]
    preview: String,
    // Projected from the persisted MIME index, not from downloaded attachment bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    has_attachment: Option<bool>,
    account: String,
    key: String,
    sender: String,
    address: String,
    subject: String,
    date: String,
    unread: bool,
    starred: bool,
    #[serde(default)]
    answered: bool,
    folder: String,
    uid: u32,
    validity: u32,
}

#[tauri::command]
fn stop_listening(token: String, state: State<'_, Listener>) -> Result<(), String> {
    let mut slot = state.0.lock().map_err(|e| e.to_string())?;
    if let Some(task) = slot.remove(&token) {
        task.abort();
    }
    if let Some(task) = slot.remove(&format!("live:{}", token)) {
        task.abort();
    }
    let prefix = format!("active-folder-live:{:?}:", token);
    let keys: Vec<String> = slot
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .cloned()
        .collect();
    for key in keys {
        if let Some(task) = slot.remove(&key) {
            task.abort();
        }
    }
    Ok(())
}

fn spawn_live_flags(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    task_token: String,
    app_handle: tauri::AppHandle,
) -> JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let account_key = serde_json::json!([host, port, login]).to_string();
        let db_path = match cache_path(&app_handle) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("Live IMAP cache: {}", e);
                return;
            }
        };
        let mut retry = 5u64;
        let mut extensions = true;
        loop {
            let result:Result<(),String>=async {
    let _slot=mail_sync::permit(&serde_json::json!([host,port,login]).to_string(),if folder.eq_ignore_ascii_case("INBOX"){mail_sync::Lane::Inbox}else{mail_sync::Lane::Active}).await?;
                    let tcp=tokio::time::timeout(Duration::from_secs(30),TcpStream::connect((host.as_str(),port))).await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?;
                    let tls=tokio::time::timeout(Duration::from_secs(30),TlsConnector::new().connect(host.as_str(),tcp.compat())).await.map_err(|_|"IMAP TLS timeout".to_string())?.map_err(|e|e.to_string())?;
                    let mut session=tokio::time::timeout(Duration::from_secs(30),Client::new(tls).login(&login,&password)).await.map_err(|_|"IMAP login timeout".to_string())?.map_err(|(e,_)|e.to_string())?;
                    let caps=tokio::time::timeout(Duration::from_secs(30),session.capabilities()).await.map_err(|_|"IMAP CAPABILITY timeout".to_string())?.map_err(|e|e.to_string())?;
                    let qresync=extensions && caps.has_str("QRESYNC") && caps.has_str("ENABLE") && session.run_command_and_check_ok("ENABLE QRESYNC").await.is_ok();
                    let mailbox=if extensions && (qresync||caps.has_str("CONDSTORE")){
                       match session.select_condstore(&folder).await{Ok(m)=>m,Err(_)=>{extensions=false;return Err("CONDSTORE rejected".into())}}
                    }else{session.examine(&folder).await.map_err(|e|e.to_string())?};
                    let validity=mailbox.uid_validity.ok_or("Missing UIDVALIDITY")?;
                    let mut modseq=mailbox.highest_modseq;
                    let mut next={
                      let db=open_cache(&db_path)?;
                      if mail_sync::epoch(&db,&account_key,&folder,validity)?{let _=app_handle.emit("imap-cache-reset",serde_json::json!({"account":account_key,"folder":folder,"validity":validity}));}
                      let max:Option<u32>=db.query_row("SELECT MAX(uid) FROM headers WHERE account=?1 AND folder=?2 AND validity=?3",params![account_key,folder,validity],|r|r.get(0)).map_err(|e|e.to_string())?;
                      max.map(|m|m.saturating_add(1)).unwrap_or_else(||mailbox.uid_next.unwrap_or(1).saturating_sub(50).max(1))
                    };
                    let mut baseline=true;
                    let mut full=false;
                    let mut op=format!("live-{}",local::serial());
                    loop {
                        local::trace(&op,"fetch_start");
                        {
                            let lower=next;
                            let mut stream=tokio::time::timeout(Duration::from_secs(30),session.uid_fetch(format!("{lower}:*"),"(UID ENVELOPE FLAGS BODYSTRUCTURE)")).await.map_err(|_|"FETCH timeout")?.map_err(|e|e.to_string())?;
                            while let Some(item)=tokio::time::timeout(Duration::from_secs(30),stream.try_next()).await.map_err(|_|"FETCH response timeout")?.map_err(|e|e.to_string())? {
                                let Some(uid)=item.uid.filter(|u|*u>=lower) else {continue;};
                                next=next.max(uid.saturating_add(1));
                                let Some(env)=item.envelope() else{continue;};
                                let from=env.from.as_ref().and_then(|v|v.first());
                                let decode=|v:Option<&[u8]>|v.map(decode_header).unwrap_or_default();
                                let address=from.map(|a|format!("{}@{}",decode(a.mailbox.as_deref()),decode(a.host.as_deref()))).unwrap_or_default();
                                let name=from.map(|a|decode(a.name.as_deref())).unwrap_or_default();
                                let payload=Incoming{local_id:0,has_attachment:None,manager_name:None,revision:0,local_folder:None,sync_status:None,outgoing_id:None,trace_id:None,origin:None,to:Vec::new(),cc:Vec::new(),reply_to:Vec::new(),thread_metadata_indexed:false,thread_metadata_version:0,references:String::new(),message_id:decode(env.message_id.as_deref()),in_reply_to:decode(env.in_reply_to.as_deref()),preview:String::new(),account:task_token.clone(),key:format!("{}:{}",validity,uid),sender:if name.is_empty(){address.clone()}else{name},address,subject:decode(env.subject.as_deref()),date:decode(env.date.as_deref()),unread:!item.flags().any(|f|f==async_imap::types::Flag::Seen),answered:item.flags().any(|f|f==async_imap::types::Flag::Answered),starred:item.flags().any(|f|f==async_imap::types::Flag::Flagged),folder:folder.clone(),uid,validity};
                                // BODYSTRUCTURE is metadata only. Index it before publishing
                                // the new header so the first visible row already has its paperclip.
                                if let Some(structure)=item.bodystructure(){
                                    save_remote_structure(&db_path,&account_key,&folder,validity,uid,structure)?;
                                }
                                let db=open_cache(&db_path)?;
                                let changed=db.execute("INSERT OR IGNORE INTO headers(account,folder,validity,uid,payload,date_utc) VALUES (?1,?2,?3,?4,?5,?6)",params![account_key,folder,validity,uid,serde_json::to_string(&payload).map_err(|e|e.to_string())?,mailparse::dateparse(&payload.date).unwrap_or(0)]).map_err(|e|e.to_string())?;
                                if changed>0{mail_sync::note_arrival(&account_key,&folder,validity,uid);local::trace(&op,"sqlite_commit");local::publish_with_origin(&db,&app_handle,&account_key,&folder,validity,uid,&op,if baseline{Some("live-baseline")}else{Some("live-arrival")})?;}
                            }
                        }
                        local::trace(&op,"fetch_done");
                        baseline=false;
                        if let Some(seq)=modseq.as_mut(){
                          if mail_sync::changed(&mut session,&db_path,&account_key,&folder,validity,seq,qresync,&app_handle).await.is_err(){extensions=false;return Err("Delta failed".into())}
                        }
                        if full{
                          let ids=session.uid_search("ALL").await.map_err(|e|e.to_string())?;
                          mail_sync::reconcile_flags(&mut session,&db_path,&account_key,&folder,validity,&ids,&task_token,&app_handle).await?;
                          full=false;
                        }
                        retry=5;
                        if caps.has_str("IDLE") {
                            let mut idle=session.idle();
                            tokio::time::timeout(Duration::from_secs(30),idle.init()).await.map_err(|_|"IMAP IDLE init timeout".to_string())?.map_err(|e|e.to_string())?;
                            {
                            use async_imap::extensions::idle::IdleResponse;
                            use imap_proto::types::Response;
                            let (wait,_interrupt)=idle.wait_with_timeout(Duration::from_secs(600));
                            full=match wait.await.map_err(|e|e.to_string())?{
                              IdleResponse::NewData(data)=>match data.parsed(){
                               Response::Expunge(_)|Response::Vanished{..}=>!qresync,
                               Response::Fetch(..)=>modseq.is_none(),
                               _=>false},
                              _=>true
                            };
                            }
                            op=format!("live-{}",local::serial());
                            local::trace(&op,"notification");
                            session=tokio::time::timeout(Duration::from_secs(30),idle.done()).await.map_err(|_|"IMAP IDLE done timeout".to_string())?.map_err(|e|e.to_string())?;
                        }else{
                            tokio::time::sleep(Duration::from_secs(15)).await;
                            op=format!("poll-{}",local::serial());
                        }
                    }
                }.await;
            if result.is_err() {
                log::warn!("Live IMAP reconnect scheduled");
            }
            tokio::time::sleep(Duration::from_secs(retry)).await;
            retry = (retry * 2).min(120);
        }
    })
}
#[tauri::command]
fn prioritize_mail_folder(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    token: String,
    app_handle: tauri::AppHandle,
    state: State<'_, Listener>,
) -> Result<(), String> {
    let mut slot = state.0.lock().map_err(|e| e.to_string())?;
    let key = format!("active-folder-live:{:?}:{}", token, folder);
    if !folder.eq_ignore_ascii_case("INBOX") && slot.contains_key(&token) && slot.contains_key(&key)
    {
        return Ok(());
    }
    let previous: Vec<String> = slot
        .keys()
        .filter(|k| k.starts_with("active-folder-live:"))
        .cloned()
        .collect();
    for k in previous {
        if let Some(task) = slot.remove(&k) {
            task.abort();
        }
    }
    if !folder.eq_ignore_ascii_case("INBOX") && slot.contains_key(&token) {
        slot.insert(
            key,
            spawn_live_flags(host, port, login, password, folder, token, app_handle),
        );
    }
    Ok(())
}
#[tauri::command]
fn clear_priority_mail_folder(state: State<'_, Listener>) -> Result<(), String> {
    let mut slot = state.0.lock().map_err(|e| e.to_string())?;
    let previous: Vec<String> = slot
        .keys()
        .filter(|k| k.starts_with("active-folder-live:"))
        .cloned()
        .collect();
    for k in previous {
        if let Some(task) = slot.remove(&k) {
            task.abort();
        }
    }
    Ok(())
}
// Select only the bounded batch, not a fully sorted copy of the archive.
fn select_archive_batch(pending:&mut Vec<u32>,recent:&HashSet<u32>){
    let limit=if recent.is_empty(){3}else{8};
    if !recent.is_empty(){pending.retain(|uid|recent.contains(uid));}
    let key=|uid:&u32|std::cmp::Reverse(*uid);
    if pending.len()>limit {
        pending.select_nth_unstable_by_key(limit,key);
        pending.truncate(limit);
    }
    pending.sort_unstable_by_key(key);
}

fn archive_text_ready(path:&std::path::Path,account:&str,folder:&str,validity:u32,uid:u32)->Result<bool,String>{
    let db=open_mail_read_cache(path)?;
    db.query_row("SELECT EXISTS(SELECT 1 FROM headers h
        JOIN remote_message_structure r USING(account,folder,validity,uid)
        JOIN bodies b USING(account,folder,validity,uid)
        WHERE h.account=?1 AND h.folder=?2 AND h.validity=?3 AND h.uid=?4
        AND r.structure='indexed-v1'
        AND coalesce(json_extract(h.payload,'$.thread_metadata_version'),0)>=3)",
        params![account,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())
}

#[tauri::command]
async fn start_listening(
    host: String,
    port: u16,
    login: String,
    password: String,
    since: String,
    token: String,
    folder: String,
    app_handle: tauri::AppHandle,
    state: State<'_, Listener>,
) -> Result<(), String> {
    if !since.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || since.len() > 11 {
        return Err("Invalid IMAP date".into());
    }
    let mut slot = state.0.lock().map_err(|e| e.to_string())?;
    if let Some(task) = slot.remove(&token) {
        task.abort();
    }
    let prefix = format!("active-folder-live:{:?}:", token);
    let keys: Vec<String> = slot
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .cloned()
        .collect();
    for key in keys {
        if let Some(task) = slot.remove(&key) {
            task.abort();
        }
    }
    // A separate, read-only INBOX connection keeps flags responsive during archive backfill.
    let live_key = format!("live:{}", token);
    if let Some(task) = slot.remove(&live_key) {
        task.abort();
    }
    if folder.eq_ignore_ascii_case("INBOX") {
        let (host, login, password, folder, task_token, app_handle) = (
            host.clone(),
            login.clone(),
            password.clone(),
            folder.clone(),
            token.clone(),
            app_handle.clone(),
        );
        let live = spawn_live_flags(host, port, login, password, folder, task_token, app_handle);
        slot.insert(live_key, live);
    }
    let pool = state
        .1
        .account(&serde_json::json!([host, port, login]).to_string())?;
    let task_token = token.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut seen = HashSet::new();
        let account_key = serde_json::json!([host, port, login]).to_string();
        let db_path = match cache_path(&app_handle) {
            Ok(p) => p,
            Err(e) => {
                let _ = app_handle.emit("imap-listener-error", e);
                return;
            }
        };
        let wake = mail_sync::archive_wake(&account_key,&folder);
        let initial_index = (|| -> Result<HashSet<(u32, u32)>, String> {
            let keep = folder_keeps_content(&db_path, &account_key, &folder)?;
            let db = open_cache(&db_path)?;
            let mut stmt = db.prepare("SELECT h.validity,h.uid FROM headers h JOIN remote_message_structure r USING(account,folder,validity,uid) JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=?1 AND h.folder=?2 AND r.structure='indexed-v1' AND coalesce(json_extract(h.payload,'$.thread_metadata_version'),0)>=3 AND (NOT ?3 OR EXISTS(SELECT 1 FROM mail_locations l JOIN mail_messages m ON m.id=l.message_id WHERE l.account=h.account AND l.folder=h.folder AND l.validity=h.validity AND l.uid=h.uid AND m.account=l.account))").map_err(|e|e.to_string())?;
            let rows = stmt
                .query_map(params![account_key, folder, keep], |r| {
                    Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?))
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<HashSet<_>, _>>()
                .map_err(|e| e.to_string())
        })();
        match initial_index {
            Ok(items) => seen.extend(items),
            Err(e) => {
                let _ = app_handle.emit("imap-listener-error", e);
                return;
            }
        }
        let mut last_policy = None;

        let mut snapshot: Option<(u32, std::time::Instant, HashSet<u32>)> = None;
        let mut retry_delay = 5u64;
        let mut last_progress: Option<(usize, usize)> = None;
        loop {
            if mail_sync::foreground_pending() || mail_sync::recent_elsewhere(&account_key,&folder) { tokio::time::sleep(Duration::from_millis(250)).await; continue; }
            let mut background_caught_up = false;
            let Ok(_slot) = mail_sync::permit(&account_key, mail_sync::Lane::Archive).await else {
                return;
            };
            if mail_sync::foreground_pending() || mail_sync::recent_elsewhere(&account_key,&folder) {drop(_slot);tokio::time::sleep(Duration::from_millis(250)).await;continue;}
            let result: Result<(), String> = tokio::time::timeout(Duration::from_secs(180),async {
                let mut session=mail_sync::archive_session(&pool,&host,port,&login,&password).await?;
                // Discover negotiated capabilities once per listener, without downloading messages.
                if last_progress.is_none() {
                    match tokio::time::timeout(Duration::from_secs(30),session.capabilities()).await.map_err(|_|"IMAP CAPABILITY timeout".to_string())? {
                        Ok(caps) => {
                            let supported=serde_json::json!({
                                "idle":caps.has_str("IDLE"),
                                "condstore":caps.has_str("CONDSTORE"),
                                "qresync":caps.has_str("QRESYNC"),
                                "notify":caps.has_str("NOTIFY"),
                                "move":caps.has_str("MOVE"),
                                "uidplus":caps.has_str("UIDPLUS")
                            });
                            if let Ok(db)=open_cache(&db_path) {
                                let _=db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES (?1,?2)",params![format!("imap-capabilities:{}",account_key),supported.to_string()]);
                            }
                            log::info!("IMAP capabilities [{}]: {}",login,supported);
                            let _=app_handle.emit("imap-capabilities",serde_json::json!({"account":login,"capabilities":supported}));
                        }
                        Err(error)=>log::warn!("IMAP CAPABILITY [{}]: {}",login,error),
                    }
                }
                let mailbox = tokio::time::timeout(Duration::from_secs(30),session.examine(&folder)).await.map_err(|_|"IMAP EXAMINE timeout".to_string())?.map_err(|e| e.to_string())?;
                let validity = mailbox.uid_validity.ok_or("Missing UIDVALIDITY")?;
                if mail_sync::epoch(&open_cache(&db_path)?,&account_key,&folder,validity)? {
                    let _=app_handle.emit("imap-cache-reset",serde_json::json!({"account":account_key,"folder":folder,"validity":validity}));
                }
                seen.retain(|(v,_)|*v==validity);
                loop {
                    let keep_content = folder_keeps_content(&db_path,&account_key,&folder)?;
                    if last_policy.is_some_and(|previous| previous != keep_content) {
                        seen.clear();
                    }
                    last_policy = Some(keep_content);
                    let full=snapshot.as_ref().is_none_or(|(v,t,_)|*v!=validity||t.elapsed()>=Duration::from_secs(600));
                    if full {
                       let ids=tokio::time::timeout(Duration::from_secs(30),session.uid_search("ALL")).await.map_err(|_|"UID SEARCH timeout")?.map_err(|e|e.to_string())?;
                       if let Some((old_validity,_,old_ids))=&snapshot {
                           if *old_validity==validity {
                               let highest=old_ids.iter().max().copied().unwrap_or(0);
                               for uid in ids.iter().copied().filter(|u|*u>highest) {
                                   mail_sync::note_arrival(&account_key,&folder,validity,uid);
                               }
                           }
                       }
                       snapshot=Some((validity,std::time::Instant::now(),ids));
                    }
                    let ids=&mut snapshot.as_mut().unwrap().2;
                    if !full{
                       let lower=ids.iter().max().copied().unwrap_or(0).saturating_add(1);
                       let delta=session.uid_search(format!("UID {lower}:*")).await.map_err(|e|e.to_string())?;
                       for uid in delta.into_iter().filter(|u|*u>=lower) {
                           if ids.insert(uid) { mail_sync::note_arrival(&account_key,&folder,validity,uid); }
                       }
                    }
                    if full {mail_sync::reconcile_flags(&mut session,&db_path,&account_key,&folder,validity,ids,&task_token,&app_handle).await?;}
                    // Only legacy document links still need original-byte reconciliation.
                    if full {for search in pending_message_searches(&db_path,&account_key,&folder)? {
                        let candidates=session.uid_search(search).await.map_err(|e|e.to_string())?;
                        for candidate in candidates {
                            let mut stream=session.uid_fetch(candidate.to_string(),"(UID BODY.PEEK[])").await.map_err(|e|e.to_string())?;
                            while let Some(item)=stream.try_next().await.map_err(|e|e.to_string())? {
                                if item.uid==Some(candidate) {
                                    if let Some(raw)=item.body() {
                                        if reconcile_pending_original(&db_path,&account_key,&folder,validity,candidate,raw)? {ids.insert(candidate);}
                                    }
                                }
                            }
                        }
                    }
                    }
                    let total=ids.len();
                    let mut pending: Vec<_> = ids.iter().copied().filter(|uid| !seen.contains(&(validity, *uid))).collect();
                    // Newly arrived mail beats historical UID backfill, even on a different folder.
                    let recent=mail_sync::recent_for_folder(&account_key,&folder,validity);
                    for uid in &recent {if seen.contains(&(validity,*uid)){mail_sync::finish_recent_text(&account_key,&folder,validity,*uid);}}
                    for uid in mail_sync::recent_originals_for_folder(&account_key,&folder,validity) {
                        if !keep_content || seen.contains(&(validity,uid)) {
                            mail_sync::finish_recent_original(&account_key,&folder,validity,uid);
                        }
                    }
                    let recent_text=mail_sync::recent_for_folder(&account_key,&folder,validity);
                    // Never let a recent original overtake a pending recent text.
                    let recent=if recent_text.is_empty() {
                        mail_sync::recent_originals_for_folder(&account_key,&folder,validity)
                    }else{recent_text};
                    let mut completed=total-pending.len();
                    let mut report=|completed:usize| { if last_progress==Some((total,completed)){return;} last_progress=Some((total,completed)); let payload=serde_json::json!({"account":login,"folder":folder,"total":total,"completed":completed,"status":if completed==total {"ready"}else{"syncing"}}); if completed==total || completed%25==0 { if let Ok(db)=open_cache(&db_path) { let _=db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES (?1,?2)",params![format!("mail-sync:{}",serde_json::json!([account_key,folder])),payload.to_string()]); } } let _=app_handle.emit("mail-sync-progress",payload); };
                    report(completed);
                    select_archive_batch(&mut pending,&recent);
                    let mut batch_count=0usize;
                    // Newest text first in this batch. Original MIME is retained in a second pass.
                    let mut retain_after_text=Vec::new();
                    for uid in pending {
                        if mail_sync::foreground_pending() || mail_sync::recent_elsewhere(&account_key,&folder) { break; }
                        let waiting_text=mail_sync::recent_for_folder(&account_key,&folder,validity);
                        if !waiting_text.is_empty() && !waiting_text.contains(&uid) {break;}
                        if waiting_text.is_empty() {
                            let waiting_originals=mail_sync::recent_originals_for_folder(&account_key,&folder,validity);
                            if !waiting_originals.is_empty() && !waiting_originals.contains(&uid) {break;}
                        }
                        tokio::task::yield_now().await;
                        // Text and header indexing may already have completed in an earlier
                        // batch. Resume at original retention rather than downloading them again.
                        if archive_text_ready(&db_path,&account_key,&folder,validity,uid)? {
                            mail_sync::finish_recent_text(&account_key,&folder,validity,uid);
                            if keep_content && !has_raw(&db_path,&account_key,&folder,validity,uid)? {
                                retain_after_text.push(uid);
                            } else {
                                mail_sync::finish_recent_original(&account_key,&folder,validity,uid);
                                if seen.insert((validity,uid)) {completed+=1;}
                            }
                            batch_count+=1;
                            continue;
                        }
                        let mut stream = session.uid_fetch(uid.to_string(), "(UID ENVELOPE FLAGS BODYSTRUCTURE)").await.map_err(|e| e.to_string())?;
                        let mut indexed_payload = None;
                        while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
                            let Some(env) = item.envelope() else { continue };
                            let from = env.from.as_ref().and_then(|v| v.first());
                            let decode = |v: Option<&[u8]>| v.map(decode_header).unwrap_or_default();
                            let address = from.map(|a| format!("{}@{}", decode(a.mailbox.as_deref()), decode(a.host.as_deref()))).unwrap_or_default();
                            let name = from.map(|a| decode(a.name.as_deref())).unwrap_or_default();
                            let payload = Incoming {local_id:0,has_attachment:None,manager_name:None,revision:0,local_folder:None,sync_status:None,outgoing_id:None,trace_id:None,origin:None,
                                to:Vec::new(),cc:Vec::new(),reply_to:Vec::new(),
                                thread_metadata_indexed: false, thread_metadata_version: 0, references: String::new(), message_id: decode(env.message_id.as_deref()), in_reply_to: decode(env.in_reply_to.as_deref()),
                                preview: String::new(), account: task_token.clone(), key: format!("{}:{}", validity, uid),
                                sender: if name.is_empty() { address.clone() } else { name },
                                address, subject: decode(env.subject.as_deref()), date: decode(env.date.as_deref()),
                                unread: !item.flags().any(|f| f == async_imap::types::Flag::Seen),
                                answered: item.flags().any(|f| f == async_imap::types::Flag::Answered),
                                starred: item.flags().any(|f| f == async_imap::types::Flag::Flagged),
                                folder: folder.clone(), uid, validity,
                            };
                            if let Some(structure) = item.bodystructure() {
                                save_remote_structure(&db_path,&account_key,&folder,validity,uid,structure)?;
                            }
                            save_header(&db_path, &account_key, &payload)?;
                            // Make the destination visible before further MIME and thread indexing.
                            local::publish(&open_cache(&db_path)?,&app_handle,&account_key,&folder,validity,uid,"archive")?;
                            indexed_payload=Some(payload);
                        }
                        drop(stream);
                        if indexed_payload.is_none(){ids.remove(&uid);}
                        if let Some(mut payload)=indexed_payload {
                            {
                                let mut headers=session.uid_fetch(uid.to_string(), "(BODY.PEEK[HEADER])").await.map_err(|e|e.to_string())?;
                                let mut received=false;
                                while let Some(item)=headers.try_next().await.map_err(|e|e.to_string())? {
                                    if let Some(raw)=item.header() {
                                        let (fields,_)=mailparse::parse_headers(raw).map_err(|e|e.to_string())?;
                                        for field in fields {
                                            match field.get_key().to_ascii_lowercase().as_str() {
                                                "message-id" => payload.message_id=field.get_value(),
                                                "in-reply-to" => payload.in_reply_to=field.get_value(),
                                                "references" => payload.references=field.get_value(),
                                                "to" => payload.to.extend(parse_participant_addresses(&field.get_value())),
                                                "cc" => payload.cc.extend(parse_participant_addresses(&field.get_value())),
                                                "reply-to" => payload.reply_to.extend(parse_participant_addresses(&field.get_value())),
                                                _ => {}
                                            }
                                        }
                                        received=true;
                                    }
                                }
                                if !received { return Err(format!("Missing IMAP header for UID {uid}")); }
                            }
                            payload.thread_metadata_indexed=true;
                            payload.thread_metadata_version=3;
                            if cached_body(&db_path,&account_key,&folder,validity,uid)?.is_none() {
                                let body=fetch_indexed_text(&mut session,&db_path,&account_key,&folder,validity,uid).await?;
                                save_body(&db_path,&account_key,&folder,validity,uid,&body)?;
                            }
                            if let Some(body)=cached_body(&db_path,&account_key,&folder,validity,uid)? { payload.preview=mail_preview(&body.text);mail_sync::finish_recent_text(&account_key,&folder,validity,uid); }
                            let (unread,starred)=save_header(&db_path,&account_key,&payload)?;
                            payload.unread=unread;
                            payload.starred=starred;
                            payload.preview.clear();
                            local::publish(&open_cache(&db_path)?,&app_handle,&account_key,&folder,validity,uid,"indexed")?;
                            if keep_content && !has_raw(&db_path,&account_key,&folder,validity,uid)? {
                                retain_after_text.push(uid);
                            } else {
                                mail_sync::finish_recent_original(&account_key,&folder,validity,uid);
                                seen.insert((validity,uid));
                                completed+=1;
                            }
                            batch_count+=1;
                            if completed==total || batch_count%5==0 { report(completed); }
                        }
                    }
                    for uid in retain_after_text {
                        if mail_sync::background_yield() || mail_sync::recent_elsewhere(&account_key,&folder) { break; }
                        let waiting_originals=mail_sync::recent_originals_for_folder(&account_key,&folder,validity);
                        if !waiting_originals.is_empty() && !waiting_originals.contains(&uid) { break; }
                        if !folder_keeps_content(&db_path,&account_key,&folder)? { break; }
                        if !has_raw(&db_path,&account_key,&folder,validity,uid)? {
                            let mut stream=session.uid_fetch(uid.to_string(),"(UID BODY.PEEK[])").await.map_err(|e|e.to_string())?;
                            let mut retained=false;
                            while let Some(item)=stream.try_next().await.map_err(|e|e.to_string())? {
                                if item.uid==Some(uid) {
                                    if let Some(raw)=item.body() {
                                        if folder_keeps_content(&db_path,&account_key,&folder)? {
                                            save_raw(&db_path,&account_key,&folder,validity,uid,raw)?;
                                            retained=true;
                                        }
                                    }
                                }
                            }
                            if !retained { continue; }
                        }
                        mail_sync::finish_recent_original(&account_key,&folder,validity,uid);
                        seen.insert((validity,uid));
                        completed+=1;
                    }
                    if batch_count!=0 { report(completed); }

                    background_caught_up=completed==total;
                    // EXAMINE is read-only. Never CLOSE or expunge on a folder switch.
                    *pool.lock().await=Some(session);
                    return Ok(());
                }
            }).await.unwrap_or_else(|_|Err("Archive batch timeout".into()));
            drop(_slot);
            let delay = if let Err(error) = result {
                last_progress = None;
                log::warn!("IMAP archive connection deferred");
                let payload = serde_json::json!({"account":login,"folder":folder,"status":"error","error":error});
                if let Ok(db) = open_cache(&db_path) {
                    let _ = db.execute(
                        "INSERT OR REPLACE INTO settings(key,payload) VALUES (?1,?2)",
                        params![
                            format!("mail-sync:{}", serde_json::json!([account_key, folder])),
                            payload.to_string()
                        ],
                    );
                }
                let _ = app_handle.emit("mail-sync-progress", payload);
                let delay = retry_delay;
                retry_delay = (retry_delay * 2).min(120);
                delay
            } else {
                retry_delay = 5;
                // Give other accounts and folders a chance between archive batches.
                if background_caught_up { 45 } else { 3 }
            };
            tokio::select!{_=tokio::time::sleep(Duration::from_secs(delay))=>{},_=wake.notified()=>{}}
        }
    });
    // Tauri's runtime returns its own JoinHandle wrapper.
    slot.insert(token, task);
    Ok(())
}

// Decode only encoded words; preserve already decoded Unicode filenames.
fn decode_filename(value: &str) -> String {
    if value.contains("=?") && value.contains("?=") {
        let decoded = decode_header(value.as_bytes());
        if !decoded.contains("=?") {
            return decoded;
        }
        let mut output = String::new();
        let mut rest = value;
        while let Some(start) = rest.find("=?") {
            output.push_str(&rest[..start]);
            let word = &rest[start..];
            let Some(end) = word[2..].find("?=").map(|i| i + 4) else {
                output.push_str(word);
                return output;
            };
            output.push_str(&decode_header(word[..end].as_bytes()));
            rest = &word[end..];
        }
        output.push_str(rest);
        output
    } else {
        value.to_owned()
    }
}

fn repair_encoded_filenames(db: &Connection) -> Result<(), String> {
    for table in ["attachments", "remote_mime_parts"] {
        let rows = {
            let mut stmt = db.prepare(&format!("SELECT rowid,filename FROM {table} WHERE instr(filename,'=?')>0 AND instr(filename,'?=')>0")).map_err(|e|e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        for (id, old) in rows {
            let decoded = decode_filename(&old);
            if decoded != old {
                db.execute(
                    &format!("UPDATE {table} SET filename=?1 WHERE rowid=?2"),
                    params![decoded, id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn decode_header(raw: &[u8]) -> String {
    let mut line = b"Subject: ".to_vec();
    line.extend(raw.iter().copied().filter(|b| *b != b'\r' && *b != b'\n'));
    line.extend_from_slice(b"\r\n\r\n");
    mailparse::parse_header(&line)
        .map(|(h, _)| h.get_value())
        .unwrap_or_else(|_| String::from_utf8_lossy(raw).into_owned())
}

#[derive(Serialize, Deserialize)]
struct RemoteFolder {
    name: String,
    delimiter: Option<String>,
    attributes: Vec<String>,
}

#[tauri::command]
async fn list_folders(
    host: String,
    port: u16,
    login: String,
    password: String,
    app_handle: tauri::AppHandle,
) -> Result<Vec<RemoteFolder>, String> {
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|(e, _)| e.to_string())?;
    let mut result = Vec::new();
    {
        let mut names = session
            .list(Some(""), Some("*"))
            .await
            .map_err(|e| e.to_string())?;
        while let Some(name) = names.try_next().await.map_err(|e| e.to_string())? {
            result.push(RemoteFolder {
                name: name.name().to_string(),
                delimiter: name.delimiter().map(str::to_string),
                attributes: name
                    .attributes()
                    .iter()
                    .map(|a| format!("{:?}", a))
                    .collect(),
            });
        }
    }
    let _ = session.logout().await;
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute(
        "INSERT OR REPLACE INTO folder_cache VALUES (?1,?2)",
        params![
            login,
            serde_json::to_string(&result).map_err(|e| e.to_string())?
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(result)
}

fn mime_body(part: &mailparse::ParsedMail<'_>, mime: &str) -> Option<String> {
    if part.ctype.mimetype.eq_ignore_ascii_case(mime)
        && part.get_content_disposition().disposition != mailparse::DispositionType::Attachment
    {
        return part.get_body().ok();
    }
    part.subparts.iter().find_map(|p| mime_body(p, mime))
}

async fn fetch_indexed_text<T>(
    session: &mut async_imap::Session<T>,
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
) -> Result<MailBody, String>
where
    T: futures_util::io::AsyncRead + futures_util::io::AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    let sections: Vec<(String, String)> = {
        let db = open_mail_read_cache(path)?;
        let mut stmt=db.prepare("SELECT section,mime_type FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND is_attachment=0 AND mime_type IN ('text/plain','text/html') ORDER BY length(section),section").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map(params![account, folder, validity, uid], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    let mut text = None;
    let mut html = None;
    for (section, kind) in sections {
        if (kind == "text/plain" && text.is_some()) || (kind == "text/html" && html.is_some()) {
            continue;
        }
        let parts = section
            .split('.')
            .map(|s| {
                s.parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("Invalid MIME section")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let section = parts
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(".");
        let mime_path =
            imap_proto::SectionPath::Part(parts.clone(), Some(imap_proto::MessageSection::Mime));
        let body_path = imap_proto::SectionPath::Part(parts, None);
        let mut header = None;
        let mut body = None;
        {
            let mut stream = session
                .uid_fetch(
                    uid.to_string(),
                    format!("(UID BODY.PEEK[{section}.MIME] BODY.PEEK[{section}])"),
                )
                .await
                .map_err(|e| e.to_string())?;
            while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
                if item.uid != Some(uid) {
                    continue;
                }
                if let Some(bytes) = item.section(&mime_path) {
                    header = Some(bytes.to_vec());
                }
                if let Some(bytes) = item.section(&body_path) {
                    body = Some(bytes.to_vec());
                }
            }
        }
        let mut raw = header.ok_or("Missing MIME header")?;
        if !raw.ends_with(b"\r\n\r\n") {
            if !raw.ends_with(b"\r\n") {
                raw.extend_from_slice(b"\r\n");
            }
            raw.extend_from_slice(b"\r\n");
        }
        raw.extend_from_slice(&body.ok_or("Missing text section")?);
        let parsed = mailparse::parse_mail(&raw).map_err(|e| e.to_string())?;
        let decoded = parsed.get_body().map_err(|e| e.to_string())?;
        if kind == "text/plain" {
            text = Some(decoded);
        } else {
            html = Some(decoded);
        }
    }

    Ok(MailBody {
        text: text.unwrap_or_default(),
        html,
    })
}


fn folder_processes_documents(db: &Connection, account: &str, folder: &str) -> Result<bool, String> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM settings s JOIN json_each(s.payload) f WHERE s.key='processing-folders' AND json_extract(f.value,'$.account')=?1 AND json_extract(f.value,'$.folder')=?2 AND coalesce(json_extract(f.value,'$.mode'),'process')='process')", params![account,folder], |r|r.get(0)).map_err(|e|e.to_string())
}

#[tauri::command(async)]
fn prioritize_mail_text(host:String,port:u16,login:String,folder:String,validity:u32,uid:u32,app_handle:tauri::AppHandle)->Result<(),String>{
    let _priority=mail_sync::foreground();
    let account=serde_json::json!([host,port,login]).to_string();
    let mut db=open_cache(&cache_path(&app_handle)?)?;
    let addresses=crm::process_visible_text(&mut db,&account,&folder,validity,uid)?;
    if !addresses.is_empty(){let _=app_handle.emit("crm-client-resolved",addresses);}
    Ok(())
}

#[tauri::command]
async fn prepare_client_documents(host: String, port: u16, login: String, folder: String, validity: u32, uid: u32, app_handle: tauri::AppHandle) -> Result<String, String> {
    use rusqlite::OptionalExtension;
    let priority = mail_sync::foreground();
    let path=cache_path(&app_handle)?;
    let account=serde_json::json!([host,port,login]).to_string();
    {
        let db=open_cache(&path)?;
        if !folder_processes_documents(&db,&account,&folder)? { return Ok("disabled".into()); }
    }
    if !has_raw(&path,&account,&folder,validity,uid)? {
        return Ok("download_required".into());
    }
    tokio::task::spawn_blocking(move || {
        let _priority = priority;
        let _timing=performance::time("visible_documents");
        let mut db=open_cache(&path)?;
        if !folder_processes_documents(&db,&account,&folder)? { return Ok("disabled".into()); }
        let id:Option<String>=db.query_row("SELECT message_id FROM mail_locations WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,folder,validity,uid],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        let Some(id)=id else {return Err("Original message not retained".into());};
        process_mime(&mut db,&id)?;
        document_extraction::process_for_message(&mut db,Some(&id))?;
        let addresses=identification::resolve_for_message(&db,Some(&id))?;
        if !addresses.is_empty() {let _=app_handle.emit("crm-client-resolved",addresses);}
        let linked:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM crm_verified_message_links om WHERE message_id=?1)",[&id],|r|r.get(0)).map_err(|e|e.to_string())?;
        let (pending,failed):(i64,i64)=db.query_row("SELECT coalesce(sum(CASE WHEN e.status IS NULL THEN 1 ELSE 0 END),0),coalesce(sum(CASE WHEN e.status='failed' THEN 1 ELSE 0 END),0) FROM documents d JOIN attachments a ON a.id=d.attachment_id LEFT JOIN document_extractions e ON e.id=(SELECT max(x.id) FROM document_extractions x WHERE x.document_id=d.id) WHERE a.message_id=?1 AND (lower(a.filename) LIKE '%.doc' OR lower(a.filename) LIKE '%.docx' OR lower(a.filename) LIKE '%.pdf' OR lower(a.filename) LIKE '%.xls' OR lower(a.filename) LIKE '%.xlsx')",[&id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|e|e.to_string())?;
        Ok(if pending>0 {"pending"} else if linked {"linked"} else if failed>0 {"failed"} else {"unresolved"}.into())
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
async fn read_email(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    uid: u32,
    validity: u32,
    app_handle: tauri::AppHandle,
    retain_original: Option<bool>,
) -> Result<MailBody, String> {
    let retain_original = retain_original.unwrap_or(true);
    let _timing=performance::time(if retain_original {"mail_original_request"}else{"mail_body_request"});
    let _priority = mail_sync::foreground();
    let timeout = if retain_original { 120 } else { 35 };
    tokio::time::timeout(Duration::from_secs(timeout), async move {
    let path = cache_path(&app_handle)?;
    let account = serde_json::json!([host, port, login]).to_string();
    if let Some(body) = cached_body(&path, &account, &folder, validity, uid)? {
        // A cached text body is not a retained original with attachments.
        if !retain_original || !folder_keeps_content(&path, &account, &folder)? || has_raw(&path, &account, &folder, validity, uid)? {
            mail_sync::finish_recent_text(&account,&folder,validity,uid);
            return Ok(body);
        }
    }
    let wait=performance::time("mail_imap_wait");
    let _slot = mail_sync::permit(
        &account,
        if retain_original { mail_sync::Lane::VisibleDocument } else { mail_sync::Lane::VisibleBody },
    )
    .await?;
    drop(wait);
    // A concurrent sync may have filled the cache while we were waiting for IMAP.
    if !retain_original {
        if let Some(body)=cached_body(&path,&account,&folder,validity,uid)? {
            mail_sync::finish_recent_text(&account,&folder,validity,uid);
            return Ok(body);
        }
    }
    let _network=performance::time("mail_imap_fetch");
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|(e, _)| e.to_string())?;
    let mailbox = session.examine(&folder).await.map_err(|e| e.to_string())?;
    if mailbox.uid_validity != Some(validity) {
        return Err("UIDVALIDITY changed; reopen folder".into());
    }
    if !retain_original || !folder_keeps_content(&path, &account, &folder)? {
        // BODYSTRUCTURE is immutable for a UID/UIDVALIDITY. Most new mail
        // already has this index; avoid another IMAP round trip and SQLite write.
        let indexed_locally:bool={
            let db=open_mail_read_cache(&path)?;
            db.query_row("SELECT EXISTS(SELECT 1 FROM remote_message_structure WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND structure='indexed-v1')",params![account,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())?
        };
        if !indexed_locally {
            let mut stream = session
                .uid_fetch(uid.to_string(), "(UID BODYSTRUCTURE)")
                .await
                .map_err(|e| e.to_string())?;
            let mut indexed = false;
            while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
                if item.uid == Some(uid) {
                    if let Some(structure) = item.bodystructure() {
                        save_remote_structure(&path, &account, &folder, validity, uid, structure)?;
                        indexed = true;
                    }
                }
            }
            if !indexed {
                return Err("Missing message structure".into());
            }
        }
        let result =
            fetch_indexed_text(&mut session, &path, &account, &folder, validity, uid).await?;
        save_body(&path, &account, &folder, validity, uid, &result)?;
        let _ = tokio::time::timeout(Duration::from_millis(300),session.logout()).await;
        return Ok(result);
    }
    let cached = cached_body(&path, &account, &folder, validity, uid)?;
    let result = {
        let mut stream = session
            .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
            .await
            .map_err(|e| e.to_string())?;
        let item = stream
            .try_next()
            .await
            .map_err(|e| e.to_string())?
            .ok_or("Message not found")?;
        let raw = item.body().ok_or("Missing message body")?;
        if folder_keeps_content(&path, &account, &folder)? {
            save_raw(&path, &account, &folder, validity, uid, raw)?;
        }
        if let Some(ref body)=cached { MailBody{text:body.text.clone(),html:body.html.clone()} } else {
        let parsed = mailparse::parse_mail(raw).map_err(|e| e.to_string())?;
        MailBody {
            text: mime_body(&parsed, "text/plain").unwrap_or_default(),
            html: mime_body(&parsed, "text/html"),
        }
        }
    };
    let _ = session.logout().await;
    if cached.is_none(){save_body(&path, &account, &folder, validity, uid, &result)?;}
    Ok(result)
    }).await.map_err(|_| "IMAP message download timeout".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attachment_filename_encoding() {
        assert_eq!(
            decode_filename("=?UTF-8?B?0KLQtdGB0YI=?= =?UTF-8?B?LmRvYw==?="),
            "Тест.doc"
        );
        assert_eq!(
            decode_filename("=?windows-1251?B?0uXx8g==?=.doc"),
            "Тест.doc"
        );
        assert_eq!(decode_filename("Счёт №1.xlsx"), "Счёт №1.xlsx");
    }
    #[test]
    fn mime_headers() {
        assert_eq!(decode_header(b"=?UTF-8?B?0KLQtdGB0YI=?="), "Тест");
        assert_eq!(decode_header(b"=?windows-1251?B?0uXx8g==?="), "Тест");
        assert_eq!(decode_header(b"Plain subject"), "Plain subject");
    }
}

#[derive(Serialize, Deserialize)]
struct MailBody {
    text: String,
    html: Option<String>,
}

#[tauri::command]
async fn mark_read(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    uid: u32,
    validity: u32,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|e| e.0.to_string())?;
    let mailbox = session.select(&folder).await.map_err(|e| e.to_string())?;
    if mailbox.uid_validity != Some(validity) {
        return Err("UIDVALIDITY changed".into());
    }
    {
        let mut results = session
            .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Seen)")
            .await
            .map_err(|e| e.to_string())?;
        while results
            .try_next()
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {}
    }
    let _ = session.logout().await;
    cache_flags(
        host,
        port,
        login,
        folder,
        uid,
        validity,
        Some(false),
        None,
        app_handle,
    )
}

#[tauri::command]
async fn mark_unread(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    uid: u32,
    validity: u32,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|e| e.0.to_string())?;
    let mailbox = session.select(&folder).await.map_err(|e| e.to_string())?;
    if mailbox.uid_validity != Some(validity) {
        return Err("UIDVALIDITY changed".into());
    }
    {
        let mut results = session
            .uid_store(uid.to_string(), "-FLAGS.SILENT (\\Seen)")
            .await
            .map_err(|e| e.to_string())?;
        while results
            .try_next()
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {}
    }
    let _ = session.logout().await;
    cache_flags(
        host,
        port,
        login,
        folder,
        uid,
        validity,
        Some(true),
        None,
        app_handle,
    )
}

fn cache_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("mail-cache.sqlite3"))
}
// The interactive read path needs neither CRM migrations nor a writer lock.
fn open_mail_read_cache(path: &std::path::Path) -> Result<Connection, String> {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_millis(750)).map_err(|e| e.to_string())?;
    Ok(db)
}

fn finish_cache_migrations(db: Connection) -> Result<Connection, String> {
    let db = commercial::migrate(db)?;
    let db = mail_identity::migrate(db)?;
    let db = blob_content::migrate(db)?;
    let db = crm::ensure_stage41(db)?;
    let db = tasks::migrate(db)?;
    commercial_memory::migrate(db)
}

fn open_cache(path: &std::path::Path) -> Result<Connection, String> {
    let db = Connection::open(path).map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA foreign_keys=ON;")
        .map_err(|e| e.to_string())?;
    mail_identity::register_hash_function(&db)?;
    // SQLite lower() only folds ASCII; Cyrillic filters need Unicode case folding.
    db.create_scalar_function(
        "barabachka_lower",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let value: Option<String> = ctx.get(0)?;
            Ok(value.map(|v| v.to_lowercase()))
        },
    )
    .map_err(|e| e.to_string())?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version == 29 || version == 30 || version == 31 || version == tasks::SCHEMA_VERSION || version == 33 || version == 34 || version == 35 || version == 36 || version == 37 || version == 38 || version == commercial_memory::SCHEMA_VERSION {
        return finish_cache_migrations(db);
    }
    if version == 28 || version == 27 {
        return finish_cache_migrations(db);
    }
    if version == 26 {
        return finish_cache_migrations(db);
    }
    if version == 25 {
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 24 {
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 23 {
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 22 {
        let db = document_archive::migrate(db)?;
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 21 {
        let db = document_intel::migrate(db)?;
        let db = document_archive::migrate(db)?;
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 20 {
        let db = ocr::migrate(db)?;
        let db = document_intel::migrate(db)?;
        let db = document_archive::migrate(db)?;
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version > commercial_memory::SCHEMA_VERSION {
        return Err("Unsupported newer cache schema".into());
    }
    static MIGRATION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _migration_guard = MIGRATION_LOCK.lock().map_err(|e| e.to_string())?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version == 29 || version == 30 || version == 31 || version == tasks::SCHEMA_VERSION || version == 33 || version == 34 || version == 35 || version == 36 || version == 37 || version == 38 || version == commercial_memory::SCHEMA_VERSION {
        return finish_cache_migrations(db);
    }
    if version == 28 || version == 27 {
        return finish_cache_migrations(db);
    }
    if version == 26 {
        return finish_cache_migrations(db);
    }
    if version == 25 {
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 24 {
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 23 {
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 22 {
        let db = document_archive::migrate(db)?;
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 21 {
        let db = document_intel::migrate(db)?;
        let db = document_archive::migrate(db)?;
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version == 20 {
        let db = ocr::migrate(db)?;
        let db = document_intel::migrate(db)?;
        let db = document_archive::migrate(db)?;
        let db = document_intel::migrate_review(db)?;
        let db = ai::migrate(db)?;
        let db = document_archive::migrate_identity(db)?;
        return finish_cache_migrations(db);
    }
    if version > commercial_memory::SCHEMA_VERSION {
        return Err("Unsupported newer cache schema".into());
    }
    if version == 19 {
        return crm::migrate(db);
    }
    if version == 18 {
        let db = migrate_search_rowids(db)?;
        return crm::migrate(db);
    }
    if version == 17 {
        let db = stage3::migrate(db)?;
        let db = migrate_search_rowids(db)?;
        return crm::migrate(db);
    }
    if version == 16 {
        let db = local::migrate(db)?;
        let db = stage3::migrate(db)?;
        let db = migrate_search_rowids(db)?;
        return crm::migrate(db);
    }
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, payload TEXT NOT NULL); CREATE TABLE IF NOT EXISTS outgoing_drafts(id TEXT PRIMARY KEY, account_key TEXT, payload TEXT NOT NULL, updated_at INTEGER NOT NULL, operation_id TEXT UNIQUE); CREATE TABLE IF NOT EXISTS outgoing_operations(operation_id TEXT PRIMARY KEY, account_key TEXT NOT NULL, raw BLOB NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()), error TEXT); CREATE TABLE IF NOT EXISTS outgoing_sync_schedule(operation_id TEXT PRIMARY KEY, next_attempt INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0); CREATE TABLE IF NOT EXISTS folder_cache(account TEXT PRIMARY KEY, payload TEXT NOT NULL); CREATE TABLE IF NOT EXISTS navigation(account TEXT PRIMARY KEY, payload TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS headers(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, payload TEXT NOT NULL, PRIMARY KEY(account,folder,validity,uid));
    CREATE TABLE IF NOT EXISTS bodies(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, payload TEXT NOT NULL, PRIMARY KEY(account,folder,validity,uid));
    CREATE TABLE IF NOT EXISTS raw_messages(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, raw BLOB NOT NULL, PRIMARY KEY(account,folder,validity,uid));
    CREATE VIRTUAL TABLE IF NOT EXISTS mail_search USING fts5(account UNINDEXED, folder UNINDEXED, validity UNINDEXED, uid UNINDEXED, subject, sender, address, body, tokenize=\'unicode61\');").map_err(|e| e.to_string())?;
    db.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS storage_migrations(version INTEGER PRIMARY KEY); CREATE TRIGGER IF NOT EXISTS search_headers_insert AFTER INSERT ON headers BEGIN DELETE FROM mail_search WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid; END; CREATE TRIGGER IF NOT EXISTS search_headers_update AFTER UPDATE ON headers BEGIN DELETE FROM mail_search WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid; END; CREATE TRIGGER IF NOT EXISTS search_headers_delete AFTER DELETE ON headers BEGIN DELETE FROM mail_search WHERE account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=OLD.account AND h.folder=OLD.folder AND h.validity=OLD.validity AND h.uid=OLD.uid; END; CREATE TRIGGER IF NOT EXISTS search_bodies_insert AFTER INSERT ON bodies BEGIN DELETE FROM mail_search WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid; END; CREATE TRIGGER IF NOT EXISTS search_bodies_update AFTER UPDATE ON bodies BEGIN DELETE FROM mail_search WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid; END; CREATE TRIGGER IF NOT EXISTS search_bodies_delete AFTER DELETE ON bodies BEGIN DELETE FROM mail_search WHERE account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=OLD.account AND h.folder=OLD.folder AND h.validity=OLD.validity AND h.uid=OLD.uid; END; DELETE FROM mail_search WHERE NOT EXISTS(SELECT 1 FROM storage_migrations WHERE version=1); INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE NOT EXISTS(SELECT 1 FROM storage_migrations WHERE version=1); INSERT OR IGNORE INTO storage_migrations VALUES(1); COMMIT;").map_err(|e|e.to_string())?;
    db.execute_batch("BEGIN IMMEDIATE;")
        .map_err(|e| e.to_string())?;
    let migrated: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=2)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !migrated {
        db.execute_batch(include_str!("../migrations/0002_mail_identity.sql"))
            .map_err(|e| e.to_string())?;
        db.execute("INSERT INTO storage_migrations VALUES(2)", [])
            .map_err(|e| e.to_string())?;
    }
    let migrated: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=3)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !migrated {
        db.execute_batch(include_str!("../migrations/0003_document_analysis.sql"))
            .map_err(|e| e.to_string())?;
        db.execute("INSERT INTO storage_migrations VALUES(3)", [])
            .map_err(|e| e.to_string())?;
    }
    let migrated: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=4)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !migrated {
        db.execute_batch(include_str!(
            "../migrations/0004_organizations_invoices.sql"
        ))
        .map_err(|e| e.to_string())?;
        db.execute("INSERT INTO storage_migrations VALUES(4)", [])
            .map_err(|e| e.to_string())?;
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS remote_message_structure(account TEXT NOT NULL, folder TEXT NOT NULL, validity INTEGER NOT NULL, uid INTEGER NOT NULL, structure TEXT NOT NULL, PRIMARY KEY(account,folder,validity,uid)); INSERT OR IGNORE INTO storage_migrations VALUES(5);").map_err(|e|e.to_string())?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS remote_mime_parts(
        account TEXT NOT NULL, folder TEXT NOT NULL, validity INTEGER NOT NULL, uid INTEGER NOT NULL,
        section TEXT NOT NULL, mime_type TEXT NOT NULL, filename TEXT, disposition TEXT,
        transfer_encoding TEXT, charset TEXT, encoded_size INTEGER CHECK(encoded_size>=0),
        is_attachment INTEGER NOT NULL CHECK(is_attachment IN (0,1)),
        PRIMARY KEY(account,folder,validity,uid,section)
    ); CREATE INDEX IF NOT EXISTS remote_mime_filename ON remote_mime_parts(account,filename COLLATE NOCASE);
    INSERT OR IGNORE INTO storage_migrations VALUES(6);").map_err(|e|e.to_string())?;
    // Preserve every legacy raw message before removing redundant copies.
    let migrated: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=7)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !migrated {
        db.execute_batch("INSERT OR IGNORE INTO mail_messages(account,raw) SELECT account,raw FROM raw_messages;
        INSERT OR IGNORE INTO mail_locations(account,folder,validity,uid,message_id) SELECT r.account,r.folder,r.validity,r.uid,m.id FROM raw_messages r JOIN mail_messages m ON m.account=r.account AND m.raw=r.raw;
        INSERT OR IGNORE INTO processing_jobs(message_id,kind) SELECT id,'mime' FROM mail_messages;
        DELETE FROM raw_messages WHERE EXISTS(SELECT 1 FROM mail_locations l JOIN mail_messages m ON m.id=l.message_id WHERE l.account=raw_messages.account AND l.folder=raw_messages.folder AND l.validity=raw_messages.validity AND l.uid=raw_messages.uid AND m.account=raw_messages.account AND m.raw=raw_messages.raw);
        INSERT INTO storage_migrations VALUES(7);").map_err(|e|e.to_string())?;
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS pending_mail_moves(account TEXT NOT NULL, source_folder TEXT NOT NULL, source_validity INTEGER NOT NULL, source_uid INTEGER NOT NULL, target_folder TEXT NOT NULL, message_id TEXT NOT NULL REFERENCES mail_messages(id), moved_at INTEGER NOT NULL DEFAULT (unixepoch()), PRIMARY KEY(account,source_folder,source_validity,source_uid)); INSERT OR IGNORE INTO storage_migrations VALUES(8);").map_err(|e|e.to_string())?;
    let repaired: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=9)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !repaired {
        repair_encoded_filenames(&db)?;
        db.execute("INSERT INTO storage_migrations VALUES(9)", [])
            .map_err(|e| e.to_string())?;
    }
    let indexed: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=10)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !indexed {
        db.execute_batch("CREATE TABLE IF NOT EXISTS mail_thread_keys(account TEXT NOT NULL, folder TEXT NOT NULL, validity INTEGER NOT NULL, uid INTEGER NOT NULL, thread_key TEXT NOT NULL, PRIMARY KEY(account,folder,validity,uid,thread_key), FOREIGN KEY(account,folder,validity,uid) REFERENCES headers(account,folder,validity,uid) ON DELETE CASCADE ON UPDATE CASCADE);
        CREATE INDEX IF NOT EXISTS mail_thread_lookup ON mail_thread_keys(account,thread_key);
        CREATE TRIGGER IF NOT EXISTS thread_keys_update AFTER UPDATE OF payload ON headers WHEN json_extract(OLD.payload,'$.message_id') IS NOT json_extract(NEW.payload,'$.message_id') OR json_extract(OLD.payload,'$.in_reply_to') IS NOT json_extract(NEW.payload,'$.in_reply_to') OR json_extract(OLD.payload,'$.references') IS NOT json_extract(NEW.payload,'$.references') BEGIN DELETE FROM mail_thread_keys WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid; END;").map_err(|e|e.to_string())?;
        let mut stmt = db
            .prepare("SELECT account,payload FROM headers")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (account, payload) = row.map_err(|e| e.to_string())?;
            let item: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
            index_thread_keys(&db, &account, &item)?;
        }
        db.execute("INSERT INTO storage_migrations VALUES(10)", [])
            .map_err(|e| e.to_string())?;
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS mail_body_segments(account TEXT NOT NULL,folder TEXT NOT NULL,validity INTEGER NOT NULL,uid INTEGER NOT NULL,parser_version INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(account,folder,validity,uid),FOREIGN KEY(account,folder,validity,uid) REFERENCES bodies(account,folder,validity,uid) ON DELETE CASCADE ON UPDATE CASCADE); INSERT OR IGNORE INTO storage_migrations VALUES(11);").map_err(|e|e.to_string())?;
    migrate_legacy_drafts(&db)?;
    let has_date: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('headers') WHERE name='date_utc')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !has_date {
        db.execute_batch("DROP TRIGGER IF EXISTS search_headers_update; CREATE TRIGGER IF NOT EXISTS search_headers_update AFTER UPDATE OF payload,account,folder,validity,uid ON headers BEGIN DELETE FROM mail_search WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid; END;").map_err(|e|e.to_string())?;
        db.execute_batch("ALTER TABLE headers ADD COLUMN date_utc INTEGER NOT NULL DEFAULT 0;")
            .map_err(|e| e.to_string())?;
        let rows: Vec<(String, String, u32, u32, String)> = {
            let mut stmt = db
                .prepare("SELECT account,folder,validity,uid,payload FROM headers")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        for (account, folder, validity, uid, payload) in rows {
            let item: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
            db.execute("UPDATE headers SET date_utc=?5 WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,folder,validity,uid,mailparse::dateparse(&item.date).unwrap_or(0)]).map_err(|e|e.to_string())?;
        }
    }
    db.execute_batch("CREATE INDEX IF NOT EXISTS headers_chronological ON headers(account,folder,validity,coalesce(json_extract(payload,'$.starred'),0) DESC,date_utc DESC,uid DESC); INSERT OR IGNORE INTO storage_migrations VALUES(13);").map_err(|e|e.to_string())?;
    db.execute_batch("DROP TRIGGER IF EXISTS search_headers_update; CREATE TRIGGER IF NOT EXISTS search_headers_update AFTER UPDATE ON headers WHEN OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid OR json_extract(OLD.payload,'$.subject') IS NOT json_extract(NEW.payload,'$.subject') OR json_extract(OLD.payload,'$.sender') IS NOT json_extract(NEW.payload,'$.sender') OR json_extract(OLD.payload,'$.address') IS NOT json_extract(NEW.payload,'$.address') BEGIN DELETE FROM mail_search WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid; INSERT INTO mail_search SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'') FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid; END; INSERT OR IGNORE INTO storage_migrations VALUES(14);").map_err(|e|e.to_string())?;
    db.execute_batch("CREATE INDEX IF NOT EXISTS headers_by_date ON headers(account,folder,validity,date_utc DESC,uid DESC); INSERT OR IGNORE INTO storage_migrations VALUES(15); CREATE TABLE IF NOT EXISTS missing_mail_locations(account TEXT NOT NULL,folder TEXT NOT NULL,validity INTEGER NOT NULL,uid INTEGER NOT NULL,PRIMARY KEY(account,folder,validity,uid)); INSERT OR IGNORE INTO storage_migrations VALUES(16); PRAGMA user_version=16; COMMIT;").map_err(|e| e.to_string())?;
    let db = local::migrate(db)?;
    let db = stage3::migrate(db)?;
    let db = migrate_search_rowids(db)?;
    crm::migrate(db)
}

/// FTS rowid lookup keeps trigger maintenance O(log N) instead of scanning
/// the whole virtual table for every header/body insert or update.
fn migrate_search_rowids(db: Connection) -> Result<Connection, String> {
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS mail_search_ids(
                account TEXT NOT NULL,
                folder TEXT NOT NULL,
                validity INTEGER NOT NULL,
                uid INTEGER NOT NULL,
                rid INTEGER NOT NULL,
                PRIMARY KEY(account,folder,validity,uid)
            );
            INSERT OR REPLACE INTO mail_search_ids(account,folder,validity,uid,rid)
                SELECT account,folder,validity,uid,rowid FROM mail_search;
            DELETE FROM mail_search WHERE rowid NOT IN (SELECT rid FROM mail_search_ids);
            DROP TRIGGER IF EXISTS search_headers_insert;
            DROP TRIGGER IF EXISTS search_headers_update;
            DROP TRIGGER IF EXISTS search_headers_delete;
            DROP TRIGGER IF EXISTS search_bodies_insert;
            DROP TRIGGER IF EXISTS search_bodies_update;
            DROP TRIGGER IF EXISTS search_bodies_delete;
            CREATE TRIGGER search_headers_insert AFTER INSERT ON headers BEGIN
                DELETE FROM mail_search WHERE rowid=(SELECT rid FROM mail_search_ids WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
                DELETE FROM mail_search_ids WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid;
                INSERT INTO mail_search(account,folder,validity,uid,subject,sender,address,body)
                    SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'')
                    FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid)
                    WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid;
                INSERT OR REPLACE INTO mail_search_ids(account,folder,validity,uid,rid)
                    VALUES(NEW.account,NEW.folder,NEW.validity,NEW.uid,last_insert_rowid());
            END;
            CREATE TRIGGER search_headers_update AFTER UPDATE ON headers
                WHEN OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid
                    OR json_extract(OLD.payload,'$.subject') IS NOT json_extract(NEW.payload,'$.subject')
                    OR json_extract(OLD.payload,'$.sender') IS NOT json_extract(NEW.payload,'$.sender')
                    OR json_extract(OLD.payload,'$.address') IS NOT json_extract(NEW.payload,'$.address')
                BEGIN
                DELETE FROM mail_search WHERE rowid IN (SELECT rid FROM mail_search_ids WHERE (account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid) OR (account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid));
                DELETE FROM mail_search_ids WHERE (account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid) OR (account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
                INSERT INTO mail_search(account,folder,validity,uid,subject,sender,address,body)
                    SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'')
                    FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid)
                    WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid;
                INSERT OR REPLACE INTO mail_search_ids(account,folder,validity,uid,rid)
                    SELECT h.account,h.folder,h.validity,h.uid,last_insert_rowid()
                    FROM headers h WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid;
            END;
            CREATE TRIGGER search_headers_delete AFTER DELETE ON headers BEGIN
                DELETE FROM mail_search WHERE rowid=(SELECT rid FROM mail_search_ids WHERE account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid);
                DELETE FROM mail_search_ids WHERE account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid;
            END;
            CREATE TRIGGER search_bodies_insert AFTER INSERT ON bodies BEGIN
                DELETE FROM mail_search WHERE rowid=(SELECT rid FROM mail_search_ids WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
                DELETE FROM mail_search_ids WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid;
                INSERT INTO mail_search(account,folder,validity,uid,subject,sender,address,body)
                    SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'')
                    FROM headers h JOIN bodies b USING(account,folder,validity,uid)
                    WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid;
                INSERT OR REPLACE INTO mail_search_ids(account,folder,validity,uid,rid)
                    SELECT h.account,h.folder,h.validity,h.uid,last_insert_rowid()
                    FROM headers h WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid;
            END;
            CREATE TRIGGER search_bodies_update AFTER UPDATE ON bodies
                WHEN OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid OR OLD.payload IS NOT NEW.payload
                BEGIN
                DELETE FROM mail_search WHERE rowid IN (SELECT rid FROM mail_search_ids WHERE (account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid) OR (account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid));
                DELETE FROM mail_search_ids WHERE (account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid) OR (account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
                INSERT INTO mail_search(account,folder,validity,uid,subject,sender,address,body)
                    SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),coalesce(json_extract(b.payload,'$.text'),'')
                    FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid)
                    WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid;
                INSERT OR REPLACE INTO mail_search_ids(account,folder,validity,uid,rid)
                    SELECT h.account,h.folder,h.validity,h.uid,last_insert_rowid()
                    FROM headers h WHERE h.account=NEW.account AND h.folder=NEW.folder AND h.validity=NEW.validity AND h.uid=NEW.uid;
            END;
            CREATE TRIGGER search_bodies_delete AFTER DELETE ON bodies BEGIN
                DELETE FROM mail_search WHERE rowid=(SELECT rid FROM mail_search_ids WHERE account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid);
                DELETE FROM mail_search_ids WHERE account=OLD.account AND folder=OLD.folder AND validity=OLD.validity AND uid=OLD.uid;
                INSERT INTO mail_search(account,folder,validity,uid,subject,sender,address,body)
                    SELECT h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(h.payload,'$.address'),''),''
                    FROM headers h WHERE h.account=OLD.account AND h.folder=OLD.folder AND h.validity=OLD.validity AND h.uid=OLD.uid;
                INSERT OR REPLACE INTO mail_search_ids(account,folder,validity,uid,rid)
                    SELECT h.account,h.folder,h.validity,h.uid,last_insert_rowid()
                    FROM headers h WHERE h.account=OLD.account AND h.folder=OLD.folder AND h.validity=OLD.validity AND h.uid=OLD.uid;
            END;",
        )
        .map_err(|e| e.to_string())?;
        db.execute(
            "INSERT OR IGNORE INTO storage_migrations(version) VALUES(19)",
            [],
        )
        .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=19;").map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            db.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
            Ok(db)
        }
        Err(e) => {
            let _ = db.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

fn index_thread_keys(db: &Connection, account: &str, item: &Incoming) -> Result<(), String> {
    for key in incoming_thread_ids(item) {
        db.execute("INSERT OR IGNORE INTO mail_thread_keys(account,folder,validity,uid,thread_key) VALUES(?1,?2,?3,?4,?5)",params![account,item.folder,item.validity,item.uid,key]).map_err(|e|e.to_string())?;
    }
    Ok(())
}
fn save_header(
    path: &std::path::Path,
    account: &str,
    item: &Incoming,
) -> Result<(bool, bool), String> {
    let mut db = open_cache(path)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    use rusqlite::OptionalExtension;
    let mut item = item.clone();
    let existing: Option<String> = tx
        .query_row(
            "SELECT payload FROM headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, item.folder, item.validity, item.uid],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(raw) = existing {
        let previous: Incoming = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        item.unread = previous.unread;
        item.starred = previous.starred;
        item.answered = previous.answered;
    }
    tx.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(account,folder,validity,uid) DO UPDATE SET payload=excluded.payload,date_utc=excluded.date_utc WHERE headers.payload IS NOT excluded.payload OR headers.date_utc IS NOT excluded.date_utc", params![account,item.folder,item.validity,item.uid,serde_json::to_string(&item).map_err(|e| e.to_string())?,mailparse::dateparse(&item.date).unwrap_or(0)]).map_err(|e| e.to_string())?;
    index_thread_keys(&tx, account, &item)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok((item.unread, item.starred))
}
fn cached_body(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
) -> Result<Option<MailBody>, String> {
    use rusqlite::OptionalExtension;
    let db = open_mail_read_cache(path)?;
    let raw: Option<String> = db
        .query_row(
            "SELECT payload FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    raw.map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
        .transpose()
}
#[derive(Serialize, Deserialize)]
struct MailSegment {
    kind: String,
    text: String,
}

const QUOTE_HEADER_LABELS: &[&str] = &[
    "отправлено",
    "скрытая копия",
    "from",
    "sent",
    "subject",
    "date",
    "bcc",
    "cc",
    "to",
    "кому",
    "от",
    "тема",
    "дата",
    "копия",
];

fn quote_header_label(trimmed: &str) -> Option<&'static str> {
    let lower = trimmed.to_lowercase();
    for label in QUOTE_HEADER_LABELS {
        if let Some(rest) = lower.strip_prefix(label) {
            if rest.trim_start().starts_with(':') {
                return Some(label);
            }
        }
    }
    None
}

fn is_reply_header_line(trimmed: &str) -> bool {
    let lower = trimmed.to_lowercase();
    let lower = lower.trim();
    (lower.starts_with("on ") && (lower.ends_with("wrote:") || lower.ends_with("wrote")))
        || [
            "писал:",
            "писала:",
            "писали:",
            "пишет:",
            "написал:",
            "написала:",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

fn is_quote_separator_line(trimmed: &str) -> bool {
    let lower = trimmed.to_lowercase();
    if [
        "исходное сообщение",
        "исходное письмо",
        "original message",
        "forwarded message",
        "пересылаемое сообщение",
        "пересылаемое письмо",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return true;
    }
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && chars
            .iter()
            .all(|c| matches!(c, '-' | '_' | '=' | '*' | '—' | '–'))
}

fn next_non_empty<'a>(lines: &[&'a str], start: usize) -> Option<&'a str> {
    lines
        .iter()
        .skip(start)
        .map(|line| line.strip_suffix('\r').unwrap_or(line).trim())
        .find(|line| !line.is_empty())
}

fn looks_like_header_block(lines: &[&str], start: usize) -> bool {
    if quote_header_label(lines[start].trim()).is_none() {
        return false;
    }
    let mut labels = std::collections::BTreeSet::new();
    for line in lines.iter().skip(start).take(10) {
        let trimmed = line.strip_suffix('\r').unwrap_or(line).trim();
        if let Some(label) = quote_header_label(trimmed) {
            labels.insert(label);
            continue;
        }
        if trimmed.is_empty() {
            if labels.len() >= 2 {
                break;
            }
            continue;
        }
        break;
    }
    if labels.len() < 2 {
        return false;
    }
    let previous = lines
        .iter()
        .take(start)
        .rev()
        .map(|line| line.strip_suffix('\r').unwrap_or(line).trim())
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let preceded = is_quote_separator_line(previous) || is_reply_header_line(previous);
    let first = quote_header_label(lines[start].trim()).unwrap_or("");
    let from_start = matches!(first, "from" | "от");
    let has_date_like = labels
        .iter()
        .any(|label| matches!(*label, "date" | "sent" | "дата" | "отправлено"));
    preceded || labels.len() >= 3 || (from_start && has_date_like)
}

fn separator_introduces_quote(lines: &[&str], index: usize) -> bool {
    let Some(next_line) = next_non_empty(lines, index + 1) else {
        return false;
    };
    if next_line.starts_with('>') || is_reply_header_line(next_line) {
        return true;
    }
    if quote_header_label(next_line).is_some() {
        return looks_like_header_block(lines, index + 1);
    }
    false
}

fn is_signature_delimiter(line: &str) -> bool {
    line.trim_end() == "--"
}

fn is_mobile_signature(trimmed: &str) -> bool {
    let lower = trimmed.to_lowercase();
    [
        "sent from my iphone",
        "sent from my ipad",
        "sent from my android",
        "sent from mail for windows",
        "get outlook for ios",
        "get outlook for android",
        "отправлено с iphone",
        "отправлено из mail.ru",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

fn split_mail_text(text: &str) -> Vec<MailSegment> {
    if text.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let last_non_empty = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.strip_suffix('\r').unwrap_or(line).trim().is_empty())
        .map(|(index, _)| index)
        .next_back();
    let mut result: Vec<MailSegment> = Vec::new();
    let mut quoted_tail = false;
    let mut signature = false;
    for (index, raw_line) in lines.iter().enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();
        let quoted_marker = trimmed.starts_with('>');
        let reply_header = is_reply_header_line(trimmed);
        let separator = is_quote_separator_line(trimmed);
        let looks_like_separator = separator && separator_introduces_quote(&lines, index);
        let header_start = quote_header_label(trimmed).is_some() && looks_like_header_block(&lines, index);
        if quoted_marker {
            signature = false;
        } else if reply_header {
            signature = false;
            // Keep following > lines hideable but preserve inline answers between quotes as body.
            // Plain text after a reply header without quote prefixes belongs to the old message.
            if !quoted_tail {
                if let Some(next) = next_non_empty(&lines, index + 1) {
                    if !next.starts_with('>') && !is_signature_delimiter(next) {
                        quoted_tail = true;
                    }
                }
            }
        } else if !quoted_tail && (looks_like_separator || header_start) {
            quoted_tail = true;
            signature = false;
        } else if !quoted_tail && is_signature_delimiter(line) {
            signature = true;
        } else if !quoted_tail
            && !signature
            && last_non_empty.is_some_and(|last| index >= last.saturating_sub(1))
            && is_mobile_signature(trimmed)
        {
            signature = true;
        }
        let kind = if quoted_marker || quoted_tail || reply_header {
            "quote"
        } else if signature {
            "signature"
        } else {
            "body"
        };
        if let Some(last) = result.last_mut().filter(|last| last.kind == kind) {
            last.text.push('\n');
            last.text.push_str(line);
        } else {
            result.push(MailSegment {
                kind: kind.into(),
                text: line.into(),
            });
        }
    }
    result
}

fn mail_preview(text: &str) -> String {
    split_mail_text(text)
        .into_iter()
        .filter(|s| s.kind == "body")
        .map(|s| s.text)
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect()
}

const SEGMENT_CACHE_VERSION:i64=4;

#[derive(Serialize,Deserialize)]
struct SegmentRange {
    kind:String,
    lines:usize,
}
fn encode_segment_ranges(text:&str)->Result<String,String>{
    let ranges:Vec<SegmentRange>=split_mail_text(text).into_iter().map(|s|SegmentRange{
        kind:s.kind,lines:s.text.bytes().filter(|b|*b==b'\n').count()+1,
    }).collect();
    serde_json::to_string(&ranges).map_err(|e|e.to_string())
}
fn decode_segment_ranges(text:&str,payload:&str)->Option<Vec<MailSegment>>{
    let ranges:Vec<SegmentRange>=serde_json::from_str(payload).ok()?;
    if text.is_empty(){return ranges.is_empty().then(Vec::new);}
    let mut lines=text.split('\n').map(|line|line.strip_suffix('\r').unwrap_or(line));
    let mut result=Vec::with_capacity(ranges.len());
    for range in ranges{
        if range.lines==0||!matches!(range.kind.as_str(),"body"|"quote"|"signature"){return None;}
        let mut part=String::new();
        for index in 0..range.lines{
            let line=lines.next()?;
            if index>0{part.push('\n');}
            part.push_str(line);
        }
        result.push(MailSegment{kind:range.kind,text:part});
    }
    if lines.next().is_some(){return None;}
    Some(result)
}

fn save_body(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    body: &MailBody,
) -> Result<(), String> {
    let _timing=performance::time("mail_body_save");
    let payload = serde_json::to_string(body).map_err(|e| e.to_string())?;
    let mut db = open_cache(path)?;
    // A repeated fetch of immutable IMAP content must not rewrite FTS, enqueue
    // CRM extraction again, or take an exclusive writer slot unnecessarily.
    let unchanged:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bodies b JOIN mail_body_segments s USING(account,folder,validity,uid)
         WHERE b.account=?1 AND b.folder=?2 AND b.validity=?3 AND b.uid=?4 AND b.payload=?5 AND s.parser_version IN (3,4))",
        params![account,folder,validity,uid,payload],|r|r.get(0)).map_err(|e|e.to_string())?;
    if unchanged {
        mail_sync::finish_recent_text(account,folder,validity,uid);
        return Ok(());
    }
    // Parse outside the write transaction so foreground reads and sync writes
    // do not have to wait for segmentation of a large message.
    let segments = encode_segment_ranges(&body.text)?;
    let wait=performance::time("body_write_wait");
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    drop(wait);
    let _write=performance::time("body_write_transaction");
    tx.execute(
        "INSERT INTO bodies(account,folder,validity,uid,payload) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(account,folder,validity,uid) DO UPDATE SET payload=excluded.payload
         WHERE bodies.payload IS NOT excluded.payload",
        params![account,folder,validity,uid,payload],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO mail_body_segments(account,folder,validity,uid,parser_version,payload) VALUES(?1,?2,?3,?4,?6,?5)
         ON CONFLICT(account,folder,validity,uid) DO UPDATE SET parser_version=excluded.parser_version,payload=excluded.payload
         WHERE mail_body_segments.parser_version IS NOT excluded.parser_version OR mail_body_segments.payload IS NOT excluded.payload",
        params![account, folder, validity, uid, segments,SEGMENT_CACHE_VERSION],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    mail_sync::finish_recent_text(account,folder,validity,uid);
    Ok(())
}

fn cached_segments(
    db: &Connection,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    text:&str,
) -> Result<Option<Vec<MailSegment>>, String> {
    use rusqlite::OptionalExtension;
    let cached: Option<(i64,String)> = db
        .query_row(
            "SELECT parser_version,payload FROM mail_body_segments WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND parser_version IN (3,4)",
            params![account, folder, validity, uid],
            |r| Ok((r.get(0)?,r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    // Invalid derived data is never a reason to lose the body or refuse display.
    Ok(match cached{
        Some((3,payload))=>serde_json::from_str(&payload).ok(),
        Some((SEGMENT_CACHE_VERSION,payload))=>decode_segment_ranges(text,&payload),
        _=>None,
    })
}

#[derive(Serialize)]
struct HydratedMail {
    text: String,
    html: Option<String>,
    segments: Vec<MailSegment>,
    attachments: Vec<AttachmentInfo>,
    body_cached: bool,
    attachment_error: bool,
}

/// Local-only hydration: reads cached body, segments and attachment metadata in one IPC call.
/// It never opens an IMAP connection; the caller uses the existing read_email path in the
/// background only when `body_cached` is false.
fn hydrate_mail_at(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
) -> Result<HydratedMail, String> {
    use rusqlite::OptionalExtension;
    let mut db = open_mail_read_cache(path)?;
    let snapshot=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let raw: Option<String> = snapshot
        .query_row(
            "SELECT payload FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let body = raw
        .map(|payload| serde_json::from_str::<MailBody>(&payload).map_err(|e| e.to_string()))
        .transpose()?;
    let body_cached = body.is_some();
    let (text, html, segments) = match body {
        Some(body) => {
            // Missing or stale segments must not turn a read into a write transaction.
            let segments = cached_segments(&snapshot, account, folder, validity, uid,&body.text)
                .ok().flatten().unwrap_or_else(|| split_mail_text(&body.text));
            (body.text, body.html, segments)
        }
        None => (String::new(), None, Vec::new()),
    };
    snapshot.commit().map_err(|e|e.to_string())?;
    let (attachments, attachment_error) =
        match list_attachments_at(&mut db, path, account, folder, validity, uid, false) {
            Ok(items) => (items, false),
            Err(_) => (Vec::new(), true),
        };
    Ok(HydratedMail {
        text,
        html,
        segments,
        attachments,
        body_cached,
        attachment_error,
    })
}

#[tauri::command(async)]
fn hydrate_mail(
    host: String,
    port: u16,
    login: String,
    folder: String,
    validity: u32,
    uid: u32,
    app_handle: tauri::AppHandle,
) -> Result<HydratedMail, String> {
    let path = cache_path(&app_handle)?;
    let account = serde_json::json!([host, port, login]).to_string();
    let _priority = mail_sync::foreground();
    let _timing=performance::time("mail_local_read");
    let started = std::time::Instant::now();
    let result = hydrate_mail_at(&path, &account, &folder, validity, uid);
    log::debug!("mail_open local_read_ms={} cached={} ok={}",started.elapsed().as_millis(),result.as_ref().map(|m|m.body_cached).unwrap_or(false),result.is_ok());
    result
}

#[tauri::command]
fn cached_mail_segments(
    host: String,
    port: u16,
    login: String,
    folder: String,
    validity: u32,
    uid: u32,
    app_handle: tauri::AppHandle,
) -> Result<Vec<MailSegment>, String> {
    let account = serde_json::json!([host, port, login]).to_string();
    let db = open_mail_read_cache(&cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let raw: String = tx
        .query_row(
            "SELECT payload FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let body: MailBody = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let segments=cached_segments(&tx,&account,&folder,validity,uid,&body.text)?.unwrap_or_else(||split_mail_text(&body.text));
    tx.commit().map_err(|e|e.to_string())?;
    Ok(segments)
}

#[tauri::command(async)]
fn load_layout(account: String, app_handle: tauri::AppHandle) -> Result<Option<String>, String> {
    use rusqlite::OptionalExtension;
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.query_row(
        "SELECT payload FROM navigation WHERE account=?1",
        params![account],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}
#[tauri::command]
fn save_layout(
    account: String,
    payload: String,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute(
        "INSERT OR REPLACE INTO navigation VALUES (?1,?2)",
        params![account, payload],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command(async)]
fn load_setting(key: String, app_handle: tauri::AppHandle) -> Result<Option<String>, String> {
    if key == secrets::DADATA_SETTING_KEY || key == secrets::ZVENO_SETTING_KEY {
        // Secrets are never returned from SQLite; use *_key_status instead.
        return Ok(None);
    }
    use rusqlite::OptionalExtension;
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.query_row(
        "SELECT payload FROM settings WHERE key=?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

const RECLAIM_DISABLED_REASON: &str = "Очистка локальных оригиналов отключена: текущая схема не позволяет доказать, что удаление mail_messages/mail_locations не затронет local_mail, очередь MOVE, отправленные письма и связанные CRM-документы. Данные сохранены; используйте только явное сжатие базы.";

// Historical selection query kept only for regression coverage of the old candidate rules.
// Production reclaim is disabled because that query does not cover every dependent table.
#[cfg(test)]
const RECLAIMABLE_RAW: &str = "FROM mail_messages m WHERE
 (SELECT count(*) FROM mail_locations l WHERE l.message_id=m.id)=1
 AND NOT EXISTS(SELECT 1 FROM mail_locations l WHERE l.message_id=m.id AND (
 NOT EXISTS(SELECT 1 FROM remote_message_structure r WHERE r.account=l.account AND r.folder=l.folder AND r.validity=l.validity AND r.uid=l.uid AND r.structure='indexed-v1')
 OR EXISTS(SELECT 1 FROM settings s JOIN json_each(s.payload) f WHERE s.key='processing-folders' AND json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder AND coalesce(json_extract(f.value,'$.mode'),'process') IN ('store','process'))))
 AND NOT EXISTS(SELECT 1 FROM pending_mail_moves p WHERE p.message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM attachments a WHERE a.message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM analysis_runs a WHERE a.message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM organization_messages a WHERE a.message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM organization_identification a WHERE a.message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM sales_request_sources a WHERE a.message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM invoice_sources a WHERE a.message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM processing_jobs j WHERE j.message_id=m.id AND j.status NOT IN ('pending','failed'))";

#[derive(Serialize, Clone, Debug)]
struct StorageCategory {
    id: String,
    label: String,
    bytes: u64,
}

#[derive(Serialize, Clone, Debug, Default)]
struct StorageLogical {
    headers_bytes: i64,
    bodies_bytes: i64,
    eml_bytes: i64,
    attachments_bytes: i64,
    segments_bytes: i64,
    drafts_outbox_bytes: i64,
    settings_templates_bytes: i64,
    total_bytes: i64,
}

#[derive(Default)]
struct StorageBreakdown {
    physical_tables_bytes: u64,
    physical_indexes_bytes: u64,
    mail_messages_table_bytes: u64,
    mail_identity_index_bytes: u64,
    document_archive_bytes: u64,
    ai_cache_bytes: u64,
}

#[derive(Serialize)]
struct StorageUsage {
    database_bytes: u64,
    wal_bytes: u64,
    reusable_bytes: u64,
    raw_bytes: i64,
    attachment_bytes: i64,
    physical_tables_bytes: u64,
    physical_indexes_bytes: u64,
    mail_messages_table_bytes: u64,
    mail_identity_index_bytes: u64,
    document_archive_bytes: u64,
    ai_cache_bytes: u64,
    backups_bytes: u64,
    backup_files: i64,
    reclaimable_messages: i64,
    reclaimable_bytes: i64,
    page_size: u64,
    page_count: u64,
    free_pages: u64,
    dbstat_available: bool,
    dbstat_message: Option<String>,
    physical_total_bytes: u64,
    categories: Vec<StorageCategory>,
    logical: StorageLogical,
    reclaim_enabled: bool,
    reclaim_reason: String,
}

fn table_exists(db: &Connection, table: &str) -> bool {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type IN ('table','view') AND name=?1)",
        params![table],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(0)
        != 0
}

fn sum_length(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get::<_, Option<i64>>(0))
        .ok()
        .flatten()
        .unwrap_or(0)
}

fn read_logical_usage(db: &Connection) -> StorageLogical {
    let len = |table: &str, expr: &str| -> i64 {
        if table_exists(db, table) {
            sum_length(
                db,
                &format!("SELECT coalesce(sum(length(CAST({expr} AS BLOB))),0) FROM {table}"),
            )
        } else {
            0
        }
    };
    let mut logical = StorageLogical {
        headers_bytes: len("headers", "payload"),
        bodies_bytes: len("bodies", "payload"),
        eml_bytes: len("raw_messages", "raw") + len("mail_messages", "raw"),
        attachments_bytes: len("attachments", "content") + if table_exists(db, "blob_content") { sum_length(db, "SELECT coalesce(sum(size),0) FROM blob_content") } else { len("document_archive", "content") },
        segments_bytes: len("mail_body_segments", "payload"),
        drafts_outbox_bytes: len("outgoing_drafts", "payload") + len("outgoing_operations", "raw"),
        settings_templates_bytes: len("settings", "payload")
            + len("templates", "body_html")
            + len("templates", "body_text")
            + len("signatures", "body_html")
            + len("signatures", "body_text")
            + len("mail_rules", "name"),
        ..Default::default()
    };
    logical.total_bytes = logical.headers_bytes
        + logical.bodies_bytes
        + logical.eml_bytes
        + logical.attachments_bytes
        + logical.segments_bytes
        + logical.drafts_outbox_bytes
        + logical.settings_templates_bytes;
    logical
}

fn storage_category_id(table: &str) -> &'static str {
    if table.starts_with("mail_search") {
        return "fts";
    }
    match table {
        "headers" | "local_mail" => "headers",
        "bodies" => "text",
        "raw_messages" | "mail_messages" => "eml",
        "attachments" => "attachments",
        "mail_body_segments" => "segments",
        "mail_thread_keys" => "threads",
        "remote_mime_parts" | "remote_message_structure" => "mime",
        "outgoing_drafts" | "outgoing_operations" | "outgoing_sync_schedule" | "smtp_envelopes"
        | "sent_links" => "outbox",
        "documents" | "document_extractions" | "document_blocks" | "document_tables"
        | "document_cells" | "analysis_runs" | "sales_requests" | "sales_request_items"
        | "sales_request_sources" | "sales_item_evidence" | "sales_request_revisions"
        | "organizations" | "own_organizations" | "contacts" | "organization_contacts"
        | "organization_messages" | "organization_identification" | "products" | "invoices"
        | "invoice_revisions" | "invoice_items" | "invoice_sources" | "delivery_terms" => {
            "crm_documents"
        }
        "document_archive" | "document_archive_links" | "document_archive_jobs" => "archive",
        "blob_content" => "blobs",
        "customer_payments" | "payment_import_batches" | "payment_manual_links"
        | "payment_link_history" | "payment_correction_history" => "payments",
        "ai_usage" | "ai_response_cache" | "ai_search_history" | "customer_memory" => "ai",
        _ => "service",
    }
}

const STORAGE_CATEGORIES: &[(&str, &str)] = &[
    ("headers", "Заголовки и локальный индекс"),
    ("text", "Текст и HTML писем"),
    ("eml", "Оригиналы EML"),
    ("attachments", "Вложения"),
    ("fts", "Полнотекстовый поиск (FTS)"),
    ("segments", "Сегменты писем и цитаты"),
    ("threads", "Индексы разговоров"),
    ("mime", "Структура MIME на сервере"),
    ("outbox", "Черновики и исходящие"),
    ("crm_documents", "CRM и документы"),
    ("archive", "Офлайн-архив документов"),
    ("blobs", "Общие бинарные данные вложений и архива"),
    ("ai", "AI-кэш и журнал запросов"),
    ("payments", "Оплаты из 1С и история исправлений"),
    ("service", "Служебные таблицы и настройки"),
    ("free", "Свободные страницы SQLite"),
];

fn read_dbstat_categories(
    db: &Connection,
    page_size: u64,
    free_pages: u64,
) -> Result<(Vec<StorageCategory>, StorageBreakdown), String> {
    let mut stmt = db
        .prepare("SELECT name, pagetype, sum(pgsize) FROM dbstat GROUP BY name,pagetype")
        .map_err(|e| format!("Модуль dbstat недоступен в этой сборке SQLite: {e}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| format!("dbstat: {e}"))?;
    let mut schema = std::collections::HashMap::new();
    let mut object_types = std::collections::HashMap::new();
    {
        let mut names = db
            .prepare("SELECT name, tbl_name, type FROM sqlite_master WHERE type IN ('table','index')")
            .map_err(|e| e.to_string())?;
        let name_rows = names
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in name_rows {
            let (name, table, kind) = row.map_err(|e| e.to_string())?;
            schema.insert(name.clone(), table);
            object_types.insert(name, kind);
        }
    }
    let mut totals: std::collections::HashMap<&'static str, u64> = STORAGE_CATEGORIES
        .iter()
        .map(|(id, _)| (*id, 0u64))
        .collect();
    let mut breakdown = StorageBreakdown::default();
    let mut free_from_dbstat = 0u64;
    for row in rows {
        let (name, pagetype, pgsize) = row.map_err(|e| e.to_string())?;
        let bytes = pgsize.max(0) as u64;
        let pagetype = pagetype.unwrap_or_default();
        let name = name.unwrap_or_default();
        if name.is_empty() || pagetype.eq_ignore_ascii_case("freelist") {
            free_from_dbstat = free_from_dbstat.saturating_add(bytes);
            continue;
        }
        let kind = object_types.get(&name).map(String::as_str).unwrap_or("");
        if kind == "index" {
            breakdown.physical_indexes_bytes = breakdown.physical_indexes_bytes.saturating_add(bytes);
            if name == "mail_messages_identity" {
                breakdown.mail_identity_index_bytes = breakdown.mail_identity_index_bytes.saturating_add(bytes);
            }
        } else if kind == "table" {
            breakdown.physical_tables_bytes = breakdown.physical_tables_bytes.saturating_add(bytes);
            match name.as_str() {
                "mail_messages" => breakdown.mail_messages_table_bytes = breakdown.mail_messages_table_bytes.saturating_add(bytes),
                "document_archive" => breakdown.document_archive_bytes = breakdown.document_archive_bytes.saturating_add(bytes),
                "ai_usage" | "ai_response_cache" | "ai_search_history" | "customer_memory" => breakdown.ai_cache_bytes = breakdown.ai_cache_bytes.saturating_add(bytes),
                _ => {}
            }
        }
        let table = schema.get(&name).map(String::as_str).unwrap_or(name.as_str());
        let id = storage_category_id(table);
        *totals.entry(id).or_insert(0) += bytes;
    }
    let free_bytes = if free_from_dbstat > 0 {
        free_from_dbstat
    } else {
        page_size.saturating_mul(free_pages)
    };
    *totals.entry("free").or_insert(0) += free_bytes;
    let categories = STORAGE_CATEGORIES
        .iter()
        .map(|(id, label)| StorageCategory {
            id: (*id).to_string(),
            label: (*label).to_string(),
            bytes: *totals.get(id).unwrap_or(&0),
        })
        .collect();
    Ok((categories, breakdown))
}

fn storage_backup_usage(path: &std::path::Path) -> (i64, u64) {
    let mut files = 0i64;
    let mut bytes = 0u64;
    let mut add_file = |meta: std::fs::Metadata| {
        if meta.is_file() {
            files += 1;
            bytes = bytes.saturating_add(meta.len());
        }
    };
    if let Some(dir) = path.parent().map(|p| p.join("backups")) {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata() { add_file(meta); }
            }
        }
    }
    if let Some(parent) = path.parent() {
        if let Ok(entries) = std::fs::read_dir(parent) {
            for entry in entries.flatten() {
                let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
                if name.starts_with("mail-cache.sqlite3.pre-v30-") && name.ends_with(".bak") {
                    if let Ok(meta) = entry.metadata() { add_file(meta); }
                }
            }
        }
    }
    (files, bytes)
}

fn storage_usage_at(path: &std::path::Path) -> Result<StorageUsage, String> {
    let db = open_cache(path)?;
    let page_size: u64 = db
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let page_count: u64 = db
        .query_row("PRAGMA page_count", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let free: u64 = db
        .query_row("PRAGMA freelist_count", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let logical = read_logical_usage(&db);
    let dbstat = read_dbstat_categories(&db, page_size, free);
    let (dbstat_available, dbstat_message, categories, breakdown) = match dbstat {
        Ok((categories, breakdown)) => (true, None, categories, breakdown),
        Err(message) => (false, Some(message), Vec::new(), StorageBreakdown::default()),
    };
    let (backup_files, backups_bytes) = storage_backup_usage(path);
    let physical_total_bytes = page_size.saturating_mul(page_count);
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    Ok(StorageUsage {
        database_bytes: std::fs::metadata(path)
            .map_err(|e| e.to_string())?
            .len(),
        wal_bytes: std::fs::metadata(std::path::PathBuf::from(wal))
            .map(|m| m.len())
            .unwrap_or(0),
        reusable_bytes: page_size.saturating_mul(free),
        raw_bytes: logical.eml_bytes,
        attachment_bytes: logical.attachments_bytes,
        physical_tables_bytes: breakdown.physical_tables_bytes,
        physical_indexes_bytes: breakdown.physical_indexes_bytes,
        mail_messages_table_bytes: breakdown.mail_messages_table_bytes,
        mail_identity_index_bytes: breakdown.mail_identity_index_bytes,
        document_archive_bytes: breakdown.document_archive_bytes,
        ai_cache_bytes: breakdown.ai_cache_bytes,
        backups_bytes,
        backup_files,
        reclaimable_messages: 0,
        reclaimable_bytes: 0,
        page_size,
        page_count,
        free_pages: free,
        dbstat_available,
        dbstat_message,
        physical_total_bytes,
        categories,
        logical,
        reclaim_enabled: false,
        reclaim_reason: RECLAIM_DISABLED_REASON.to_string(),
    })
}

#[derive(Serialize)]
struct TableCount {
    table: String,
    rows: i64,
}

#[derive(Serialize)]
struct KeyIssue {
    id: String,
    label: String,
    count: i64,
}

#[derive(Serialize)]
struct StatusCount {
    status: String,
    count: i64,
}

#[derive(Serialize)]
struct ForeignKeyViolation {
    table: String,
    rowid: Option<i64>,
    parent: String,
    fkid: i64,
}

#[derive(Serialize)]
struct OriginalStats {
    mail_messages: i64,
    mail_messages_bytes: i64,
    raw_messages: i64,
    raw_messages_bytes: i64,
    mail_locations: i64,
    missing_originals_by_location: i64,
}

#[derive(Serialize)]
struct AttachmentStats {
    attachments: i64,
    attachments_bytes: i64,
    orphan_attachments: i64,
    remote_parts: i64,
    remote_attachments: i64,
    remote_parts_missing_header: i64,
}

#[derive(Serialize)]
struct DraftOutboxStats {
    drafts_total: i64,
    drafts_linked: i64,
    drafts_unlinked: i64,
    operations_total: i64,
    operations_by_status: Vec<StatusCount>,
    unknown_operations: i64,
    smtp_envelopes: i64,
    orphan_smtp_envelopes: i64,
    sent_links: i64,
    orphan_sent_links: i64,
}

#[derive(Serialize)]
struct MoveStats {
    move_jobs_by_phase: Vec<StatusCount>,
    ready_moves: i64,
    orphan_move_jobs: i64,
    pending_mail_moves: i64,
    pending_moves_missing_message: i64,
    pending_moves_missing_local_mail: i64,
    legacy_moves: i64,
    missing_mail_locations: i64,
}

#[derive(Serialize)]
struct StorageDiagnostics {
    quick_check_ok: bool,
    quick_check: Vec<String>,
    foreign_key_violations: i64,
    foreign_key_samples: Vec<ForeignKeyViolation>,
    counts: Vec<TableCount>,
    composite_key_issues: Vec<KeyIssue>,
    duplicate_originals: i64,
    originals: OriginalStats,
    attachments: AttachmentStats,
    drafts_outbox: DraftOutboxStats,
    moves: MoveStats,
    processing_jobs: Vec<StatusCount>,
}

fn scalar_i64(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get::<_, Option<i64>>(0))
        .ok()
        .flatten()
        .unwrap_or(0)
}

fn status_counts(db: &Connection, sql: &str) -> Vec<StatusCount> {
    let Ok(mut stmt) = db.prepare(sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok(StatusCount {
            status: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
            count: r.get::<_, i64>(1)?,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(|r| r.ok()).collect()
}

fn storage_diagnostics_at(path: &std::path::Path) -> Result<StorageDiagnostics, String> {
    if !path.exists() {
        return Err("Файл базы данных ещё не создан".into());
    }
    let db = Connection::open(path).map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    // Read-only diagnostics: query_only blocks any accidental write on this connection.
    db.execute_batch("PRAGMA query_only=ON;")
        .map_err(|e| e.to_string())?;

    let mut quick_check = Vec::new();
    {
        let mut stmt = db.prepare("PRAGMA quick_check").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for row in rows {
            if quick_check.len() < 200 {
                quick_check.push(row.map_err(|e| e.to_string())?);
            }
        }
    }
    let quick_check_ok = quick_check.len() == 1 && quick_check[0].eq_ignore_ascii_case("ok");

    let mut foreign_key_violations = 0i64;
    let mut foreign_key_samples = Vec::new();
    {
        let mut stmt = db
            .prepare("PRAGMA foreign_key_check")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ForeignKeyViolation {
                    table: r.get(0)?,
                    rowid: r.get(1).ok(),
                    parent: r.get(2)?,
                    fkid: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let item = row.map_err(|e| e.to_string())?;
            foreign_key_violations += 1;
            if foreign_key_samples.len() < 50 {
                foreign_key_samples.push(item);
            }
        }
    }

    let count_tables = [
        "headers",
        "bodies",
        "raw_messages",
        "mail_messages",
        "mail_locations",
        "local_mail",
        "attachments",
        "remote_mime_parts",
        "remote_message_structure",
        "mail_body_segments",
        "mail_thread_keys",
        "outgoing_drafts",
        "outgoing_operations",
        "smtp_envelopes",
        "sent_links",
        "pending_mail_moves",
        "move_jobs",
        "processing_jobs",
        "labels",
        "mail_labels",
        "mail_rules",
        "templates",
        "signatures",
        "documents",
        "organization_messages",
        "organizations",
        "invoices",
    ];
    let counts = count_tables
        .iter()
        .filter(|table| table_exists(&db, table))
        .map(|table| TableCount {
            table: (*table).to_string(),
            rows: scalar_i64(&db, &format!("SELECT count(*) FROM {table}")),
        })
        .collect();

    let issues: Vec<KeyIssue> = [
        (
            "headers_missing_body",
            "Заголовки без текста/HTML (составной ключ)",
            "SELECT count(*) FROM headers h LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE b.account IS NULL",
        ),
        (
            "bodies_missing_header",
            "Тексты без заголовка (составной ключ)",
            "SELECT count(*) FROM bodies b LEFT JOIN headers h USING(account,folder,validity,uid) WHERE h.account IS NULL",
        ),
        (
            "local_mail_missing_header",
            "local_mail без заголовка (составной ключ)",
            "SELECT count(*) FROM local_mail l LEFT JOIN headers h USING(account,folder,validity,uid) WHERE h.account IS NULL",
        ),
        (
            "headers_missing_local_mail",
            "Заголовки без записи local_mail",
            "SELECT count(*) FROM headers h LEFT JOIN local_mail l USING(account,folder,validity,uid) WHERE l.id IS NULL",
        ),
        (
            "segments_missing_body",
            "Сегменты без текста письма",
            "SELECT count(*) FROM mail_body_segments s LEFT JOIN bodies b USING(account,folder,validity,uid) WHERE b.account IS NULL",
        ),
        (
            "thread_keys_missing_header",
            "Индекс разговоров без заголовка",
            "SELECT count(*) FROM mail_thread_keys t LEFT JOIN headers h USING(account,folder,validity,uid) WHERE h.account IS NULL",
        ),
        (
            "remote_parts_missing_header",
            "Структура MIME без заголовка",
            "SELECT count(*) FROM remote_mime_parts r LEFT JOIN headers h USING(account,folder,validity,uid) WHERE h.account IS NULL",
        ),
        (
            "locations_missing_message",
            "Позиции писем без оригинала mail_messages",
            "SELECT count(*) FROM mail_locations l LEFT JOIN mail_messages m ON m.id=l.message_id WHERE m.id IS NULL",
        ),
        (
            "pending_moves_missing_message",
            "Ожидающие MOVE без оригинала",
            "SELECT count(*) FROM pending_mail_moves p LEFT JOIN mail_messages m ON m.id=p.message_id WHERE m.id IS NULL",
        ),
        (
            "pending_moves_missing_local_mail",
            "Ожидающие MOVE без записи local_mail",
            "SELECT count(*) FROM pending_mail_moves p LEFT JOIN local_mail l ON l.account=p.account AND l.folder=p.source_folder AND l.validity=p.source_validity AND l.uid=p.source_uid WHERE l.id IS NULL",
        ),
    ]
    .into_iter()
    .map(|(id, label, sql)| KeyIssue {
        id: id.to_string(),
        label: label.to_string(),
        count: scalar_i64(&db, sql),
    })
    .collect();

    let duplicate_originals = scalar_i64(
        &db,
        "SELECT count(*) FROM raw_messages r WHERE EXISTS(SELECT 1 FROM mail_locations l JOIN mail_messages m ON m.id=l.message_id WHERE l.account=r.account AND l.folder=r.folder AND l.validity=r.validity AND l.uid=r.uid AND m.raw=r.raw)",
    );

    let originals = OriginalStats {
        mail_messages: scalar_i64(&db, "SELECT count(*) FROM mail_messages"),
        mail_messages_bytes: scalar_i64(
            &db,
            "SELECT coalesce(sum(length(raw)),0) FROM mail_messages",
        ),
        raw_messages: scalar_i64(&db, "SELECT count(*) FROM raw_messages"),
        raw_messages_bytes: scalar_i64(
            &db,
            "SELECT coalesce(sum(length(raw)),0) FROM raw_messages",
        ),
        mail_locations: scalar_i64(&db, "SELECT count(*) FROM mail_locations"),
        missing_originals_by_location: scalar_i64(
            &db,
            "SELECT count(*) FROM mail_locations l LEFT JOIN mail_messages m ON m.id=l.message_id WHERE m.id IS NULL",
        ),
    };

    let attachments = AttachmentStats {
        attachments: scalar_i64(&db, "SELECT count(*) FROM attachments"),
        attachments_bytes: scalar_i64(
            &db,
            "SELECT coalesce(sum(coalesce(length(b.content),length(a.content))),0) FROM attachments a LEFT JOIN blob_content b ON b.sha256=a.blob_sha256",
        ),
        orphan_attachments: scalar_i64(
            &db,
            "SELECT count(*) FROM attachments a LEFT JOIN mail_messages m ON m.id=a.message_id WHERE m.id IS NULL",
        ),
        remote_parts: scalar_i64(&db, "SELECT count(*) FROM remote_mime_parts"),
        remote_attachments: scalar_i64(
            &db,
            "SELECT count(*) FROM remote_mime_parts WHERE is_attachment=1",
        ),
        remote_parts_missing_header: scalar_i64(
            &db,
            "SELECT count(*) FROM remote_mime_parts r LEFT JOIN headers h USING(account,folder,validity,uid) WHERE h.account IS NULL",
        ),
    };

    let drafts_outbox = DraftOutboxStats {
        drafts_total: scalar_i64(&db, "SELECT count(*) FROM outgoing_drafts"),
        drafts_linked: scalar_i64(
            &db,
            "SELECT count(*) FROM outgoing_drafts WHERE operation_id IS NOT NULL",
        ),
        drafts_unlinked: scalar_i64(
            &db,
            "SELECT count(*) FROM outgoing_drafts WHERE operation_id IS NULL",
        ),
        operations_total: scalar_i64(&db, "SELECT count(*) FROM outgoing_operations"),
        operations_by_status: status_counts(
            &db,
            "SELECT status, count(*) FROM outgoing_operations GROUP BY status ORDER BY status",
        ),
        unknown_operations: scalar_i64(
            &db,
            "SELECT count(*) FROM outgoing_operations WHERE status IS NULL OR lower(trim(status)) NOT IN ('queued','sending','uncertain','accepted','append_pending','synced','failed','sent','cancelled','expired')",
        ),
        smtp_envelopes: scalar_i64(&db, "SELECT count(*) FROM smtp_envelopes"),
        orphan_smtp_envelopes: scalar_i64(
            &db,
            "SELECT count(*) FROM smtp_envelopes e LEFT JOIN outgoing_operations o ON o.operation_id=e.operation_id WHERE o.operation_id IS NULL",
        ),
        sent_links: scalar_i64(&db, "SELECT count(*) FROM sent_links"),
        orphan_sent_links: scalar_i64(
            &db,
            "SELECT count(*) FROM sent_links s LEFT JOIN outgoing_operations o ON o.operation_id=s.operation_id LEFT JOIN headers h ON h.account=s.account AND h.folder=s.folder AND h.validity=s.validity AND h.uid=s.uid WHERE o.operation_id IS NULL OR h.account IS NULL",
        ),
    };

    let moves = MoveStats {
        move_jobs_by_phase: status_counts(
            &db,
            "SELECT phase, count(*) FROM move_jobs GROUP BY phase ORDER BY phase",
        ),
        ready_moves: scalar_i64(
            &db,
            "SELECT count(*) FROM move_jobs WHERE due<=unixepoch() AND phase IN ('queued','dispatch','review')",
        ),
        orphan_move_jobs: scalar_i64(
            &db,
            "SELECT count(*) FROM move_jobs j LEFT JOIN local_mail l ON l.id=j.mail_id WHERE l.id IS NULL",
        ),
        pending_mail_moves: scalar_i64(&db, "SELECT count(*) FROM pending_mail_moves"),
        pending_moves_missing_message: scalar_i64(
            &db,
            "SELECT count(*) FROM pending_mail_moves p LEFT JOIN mail_messages m ON m.id=p.message_id WHERE m.id IS NULL",
        ),
        pending_moves_missing_local_mail: scalar_i64(
            &db,
            "SELECT count(*) FROM pending_mail_moves p LEFT JOIN local_mail l ON l.account=p.account AND l.folder=p.source_folder AND l.validity=p.source_validity AND l.uid=p.source_uid WHERE l.id IS NULL",
        ),
        legacy_moves: scalar_i64(&db, "SELECT count(*) FROM legacy_moves"),
        missing_mail_locations: scalar_i64(&db, "SELECT count(*) FROM missing_mail_locations"),
    };

    let processing_jobs = status_counts(
        &db,
        "SELECT kind || ':' || status, count(*) FROM processing_jobs GROUP BY kind, status ORDER BY kind, status",
    );

    Ok(StorageDiagnostics {
        quick_check_ok,
        quick_check,
        foreign_key_violations,
        foreign_key_samples,
        counts,
        composite_key_issues: issues,
        duplicate_originals,
        originals,
        attachments,
        drafts_outbox,
        moves,
        processing_jobs,
    })
}

#[tauri::command(async)]
async fn storage_diagnostics(app_handle: tauri::AppHandle) -> Result<StorageDiagnostics, String> {
    let path = cache_path(&app_handle)?;
    tokio::task::spawn_blocking(move || storage_diagnostics_at(&path))
        .await
        .map_err(|e| e.to_string())?
}

// Explicit maintenance only: never compact automatically on startup or folder changes.
#[tauri::command]
async fn compact_storage(app_handle: tauri::AppHandle) -> Result<(), String> {
    let path = cache_path(&app_handle)?;
    tokio::task::spawn_blocking(move || {
        let _guard = storage_backup::maintenance_guard()?;
        let db = open_cache(&path)?;
        let (busy, _, _): (i64, i64, i64) = db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|e| e.to_string())?;
        if busy != 0 {
            return Err("Database busy; retry later".into());
        }
        // A WAL-only maintenance request must not rewrite a multi-gigabyte
        // archive when there are no free pages to reclaim.
        let free_pages:u64=db.query_row("PRAGMA freelist_count",[],|r|r.get(0)).map_err(|e|e.to_string())?;
        if free_pages==0{return Ok(());}
        let file_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        if let Some(free) = mail_identity::available_space(dir) {
            let required = file_bytes.saturating_mul(2).saturating_add(64 * 1024 * 1024);
            if free < required {
                return Err(format!(
                    "Недостаточно свободного места для уплотнения: нужно около {} МБ, доступно {} МБ",
                    required / (1024 * 1024),
                    free / (1024 * 1024)
                ));
            }
        }
        db.execute_batch("VACUUM").map_err(|e| e.to_string())?;
        let (busy, _, _): (i64, i64, i64) = db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|e| e.to_string())?;
        if busy != 0 {
            return Err("Compaction completed but WAL is busy".into());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

// Deletion of local originals is disabled until the safety proof covers every dependent table.
#[tauri::command(async)]
async fn reclaim_storage(_app_handle: tauri::AppHandle) -> Result<u64, String> {
    Err(RECLAIM_DISABLED_REASON.into())
}

#[tauri::command]
async fn storage_usage(app_handle: tauri::AppHandle) -> Result<StorageUsage, String> {
    let path = cache_path(&app_handle)?;
    tokio::task::spawn_blocking(move || storage_usage_at(&path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn save_setting(key: String, payload: String, app_handle: tauri::AppHandle) -> Result<(), String> {
    if ["ai-connection:","ai-catalog:","ai-model-choices:"].iter().any(|prefix|key.starts_with(*prefix)){return Err("Используйте настройки подключений AI".into());}
    if key == secrets::DADATA_SETTING_KEY || key == secrets::ZVENO_SETTING_KEY {
        return Err("API-ключ хранится в системном хранилище секретов и не сохраняется в SQLite".into());
    }
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute(
        "INSERT OR REPLACE INTO settings VALUES (?1,?2)",
        params![key, payload],
    )
    .map_err(|e| e.to_string())?;
    if key=="processing-folders" {
        MIME_ANALYSIS_WAKE.notify_one();
        DOCUMENT_ANALYSIS_WAKE.notify_one();
    }
    if key.starts_with("smtp:") {
        // A corrected Sent mode/folder should take effect for the existing
        // accepted backlog instead of waiting for an old backoff interval.
        db.execute("UPDATE outgoing_sync_schedule SET next_attempt=0,attempts=0 WHERE operation_id IN (SELECT operation_id FROM outgoing_operations WHERE account_key=?1 AND status IN ('accepted','append_pending'))", [&key]).map_err(|e| e.to_string())?;
        outbox::SENT.notify_one();
    }
    Ok(())
}
#[tauri::command(async)]
fn cached_sync_progress(app_handle: tauri::AppHandle) -> Result<Vec<serde_json::Value>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt = db
        .prepare("SELECT payload FROM settings WHERE key LIKE 'mail-sync:%'")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.map(|r| serde_json::from_str(&r.map_err(|e| e.to_string())?).map_err(|e| e.to_string()))
        .collect()
}
#[tauri::command]
fn cached_mail(
    host: String,
    port: u16,
    login: String,
    app_handle: tauri::AppHandle,
) -> Result<Vec<Incoming>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let account = serde_json::json!([host, port, login]).to_string();
    let mut stmt = db
        .prepare("SELECT payload FROM local_headers WHERE account=?1 ORDER BY uid")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![account], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.map(|r| {
        let mut item: Incoming =
            serde_json::from_str(&r.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        item.preview.clear();
        Ok(item)
    })
    .collect()
}
#[derive(Serialize, Deserialize)]
struct MailPageCursor {
    date_utc: i64,
    local_id: i64,
}
#[derive(Serialize)]
struct MailPage {
    items: Vec<Incoming>,
    next_cursor: Option<MailPageCursor>,
}

// Stable descending order within a mailbox generation.
#[tauri::command(async)]
fn cached_mail_page(
    host: String,
    port: u16,
    login: String,
    folder: String,
    cursor: Option<MailPageCursor>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<MailPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let account = serde_json::json!([host, port, login]).to_string();
    folder_page(&db, &account, &folder, cursor, limit)
}

// Attach the manager to the same local page response before the list becomes visible.
fn attach_page_managers<'a>(db: &Connection, headers: impl Iterator<Item = &'a mut Incoming>) {
    let headers: Vec<&mut Incoming> = headers.collect();
    let ids: Vec<i64> = headers.iter().map(|h| h.local_id).collect();
    match stage3::mail_manager_names(db, &ids) {
        Ok(mut names) => {
            for header in headers {
                header.manager_name = Some(names.remove(&header.local_id));
            }
        }
        Err(_) => log::debug!("CRM manager metadata unavailable for local page"),
    }
}

fn folder_page(
    db: &Connection,
    account: &str,
    folder: &str,
    cursor: Option<MailPageCursor>,
    limit: Option<u32>,
) -> Result<MailPage, String> {
    let size = limit.unwrap_or(100).clamp(1, 500) as usize;
    let mut stmt=db.prepare("SELECT payload,date_utc,id FROM local_headers WHERE account=?1 AND local_folder=?2 AND (?3 IS NULL OR (date_utc,id)<(?3,?4)) ORDER BY date_utc DESC,id DESC LIMIT ?5").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(
            params![
                account,
                folder,
                cursor.as_ref().map(|c| c.date_utc),
                cursor.as_ref().map(|c| c.local_id),
                size + 1
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut last = None;
    let mut has_more = false;
    for row in rows {
        let (payload, date_utc, local_id) = row.map_err(|e| e.to_string())?;
        if items.len() == size {
            has_more = true;
            break;
        }
        let mut item: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
        item.preview.clear();
        items.push(item);
        last = Some(MailPageCursor { date_utc, local_id });
    }
    attach_page_managers(db, items.iter_mut());
    Ok(MailPage {
        items,
        next_cursor: if has_more { last } else { None },
    })
}

#[derive(Serialize)]
struct MailFolderCount {
    folder: String,
    total: i64,
    unread: i64,
}

#[tauri::command(async)]
fn cached_mail_counts(
    host: String,
    port: u16,
    login: String,
    app_handle: tauri::AppHandle,
) -> Result<Vec<MailFolderCount>, String> {
    let db = open_mail_read_cache(&cache_path(&app_handle)?)?;
    let account = serde_json::json!([host, port, login]).to_string();
    let mut stmt=db.prepare("SELECT local_folder,COUNT(*),SUM(l.unread) FROM local_mail l LEFT JOIN missing_mail_locations m USING(account,folder,validity,uid) LEFT JOIN mailbox_epochs e ON e.account=l.account AND e.folder=l.folder WHERE l.account=?1 AND (l.id IN (SELECT mail_id FROM move_jobs) OR (m.uid IS NULL AND (e.validity IS NULL OR e.validity=l.validity))) GROUP BY local_folder").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(params![account], |r| {
            Ok(MailFolderCount {
                folder: r.get(0)?,
                total: r.get(1)?,
                unread: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct MailPageAccount {
    host: String,
    port: u16,
    login: String,
}
#[derive(Serialize, Deserialize)]
struct UnifiedMailCursor {
    #[serde(default)]
    rank: i64,
    starred: i64,
    date_utc: i64,
    account_key: String,
    folder: String,
    validity: u32,
    uid: u32,
}
#[derive(Serialize)]
struct UnifiedMailItem {
    account_key: String,
    login: String,
    header: Incoming,
}
#[derive(Serialize)]
struct UnifiedMailPage {
    items: Vec<UnifiedMailItem>,
    next_cursor: Option<UnifiedMailCursor>,
}

#[tauri::command(async)]
fn cached_inbox_page(
    accounts: Vec<MailPageAccount>,
    cursor: Option<UnifiedMailCursor>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<UnifiedMailPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let size = limit.unwrap_or(100).clamp(1, 500) as usize;
    let keys: Vec<String> = accounts
        .iter()
        .map(|a| serde_json::json!([a.host, a.port, a.login]).to_string())
        .collect();
    let logins: std::collections::HashMap<String, String> = keys
        .iter()
        .cloned()
        .zip(accounts.iter().map(|a| a.login.clone()))
        .collect();
    let keys_json = serde_json::to_string(&keys).map_err(|e| e.to_string())?;
    let mut stmt=db.prepare("SELECT h.payload,h.account,h.folder,h.validity,h.uid,0+0,h.date_utc FROM local_headers h WHERE h.account IN (SELECT value FROM json_each(?1)) AND upper(h.local_folder)='INBOX' AND (?2 IS NULL OR (0+0,h.date_utc,h.account,h.folder,h.validity,h.uid)<(?2,?3,?4,?5,?6,?7)) ORDER BY 0+0 DESC,h.date_utc DESC,h.account DESC,h.folder DESC,h.validity DESC,h.uid DESC LIMIT ?8").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(
            params![
                keys_json,
                cursor.as_ref().map(|c| c.starred),
                cursor.as_ref().map(|c| c.date_utc),
                cursor.as_ref().map(|c| c.account_key.as_str()),
                cursor.as_ref().map(|c| c.folder.as_str()),
                cursor.as_ref().map(|c| c.validity),
                cursor.as_ref().map(|c| c.uid),
                size + 1
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u32>(3)?,
                    r.get::<_, u32>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut last = None;
    let mut more = false;
    for row in rows {
        let (payload, account_key, folder, validity, uid, starred, date_utc) =
            row.map_err(|e| e.to_string())?;
        if items.len() == size {
            more = true;
            break;
        }
        let mut header: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
        header.preview.clear();
        let login = logins
            .get(&account_key)
            .cloned()
            .ok_or("Unknown cached account")?;
        items.push(UnifiedMailItem {
            account_key: account_key.clone(),
            login,
            header,
        });
        last = Some(UnifiedMailCursor {
            rank: 0,
            starred,
            date_utc,
            account_key,
            folder,
            validity,
            uid,
        });
    }
    attach_page_managers(&db, items.iter_mut().map(|item| &mut item.header));
    Ok(UnifiedMailPage {
        items,
        next_cursor: if more { last } else { None },
    })
}

fn thread_ids(value: &str) -> Vec<String> {
    let bracketed: Vec<String> = value
        .split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>').map(|(id, _)| id))
        .filter(|id| !id.is_empty() && !id.chars().any(|c| c.is_whitespace() || c == '<'))
        .map(str::to_owned)
        .collect();
    if !bracketed.is_empty() {
        return bracketed;
    }
    value
        .split_whitespace()
        .filter(|id| id.contains('@') && !id.contains('<') && !id.contains('>'))
        .map(str::to_owned)
        .collect()
}

fn incoming_thread_ids(item: &Incoming) -> Vec<String> {
    [&item.message_id, &item.in_reply_to, &item.references]
        .into_iter()
        .flat_map(|value| thread_ids(value))
        .collect()
}

fn cached_mail_thread_at(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
) -> Result<Vec<Incoming>, String> {
    let mut db = open_cache(path)?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    let payload: String = tx.query_row("SELECT payload FROM local_headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())?;
    let seed: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
    let mut members = HashSet::from([(seed.folder.clone(), seed.validity, seed.uid)]);
    let mut queue = vec![seed];
    let mut visited = HashSet::new();
    {
        let mut stmt = tx.prepare("SELECT h.payload,CASE WHEN coalesce(json_extract(h.payload,'$.preview'),'')='' THEN (SELECT coalesce(json_extract(b.payload,'$.text'),'') FROM bodies b WHERE b.account=h.account AND b.folder=h.folder AND b.validity=h.validity AND b.uid=h.uid) ELSE NULL END FROM mail_thread_keys k CROSS JOIN local_headers h WHERE k.account=?1 AND k.thread_key=?2 AND h.account=k.account AND h.folder=k.folder AND h.validity=k.validity AND h.uid=k.uid ORDER BY h.folder,h.validity,h.uid").map_err(|e|e.to_string())?;
        let mut cursor = 0;
        while cursor < queue.len() {
            for id in incoming_thread_ids(&queue[cursor]) {
                if !visited.insert(id.clone()) {
                    continue;
                }
                let rows = stmt
                    .query_map(params![account, id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
                    .map_err(|e| e.to_string())?;
                for row in rows {
                    let (payload, body_text) = row.map_err(|e| e.to_string())?;
                    let mut item: Incoming = serde_json::from_str(&payload)
                        .map_err(|e| e.to_string())?;
                    if item.preview.is_empty() {
                        if let Some(text) = body_text {
                            item.preview = mail_preview(&text);
                        }
                    }
                    if members.insert((item.folder.clone(), item.validity, item.uid)) {
                        queue.push(item);
                    }
                }
            }
            cursor += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(queue)
}

#[tauri::command]
fn cached_mail_thread(
    host: String,
    port: u16,
    login: String,
    folder: String,
    validity: u32,
    uid: u32,
    app_handle: tauri::AppHandle,
) -> Result<Vec<Incoming>, String> {
    let account = serde_json::json!([host, port, login]).to_string();
    cached_mail_thread_at(&cache_path(&app_handle)?, &account, &folder, validity, uid)
}

#[tauri::command(async)]
fn cached_folders(
    login: String,
    app_handle: tauri::AppHandle,
) -> Result<Vec<RemoteFolder>, String> {
    use rusqlite::OptionalExtension;
    let db = open_cache(&cache_path(&app_handle)?)?;
    let raw: Option<String> = db
        .query_row(
            "SELECT payload FROM folder_cache WHERE account=?1",
            params![login],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    raw.map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
        .transpose()
        .map(|v| v.unwrap_or_default())
}

#[tauri::command]
fn store_password(login: String, password: String) -> Result<(), String> {
    secrets::KeychainStore.set("Barabachka.IMAP", &login, &password)
}
#[tauri::command]
fn load_password(login: String) -> Result<Option<String>, String> {
    secrets::KeychainStore.get("Barabachka.IMAP", &login)
}
#[tauri::command]
fn forget_password(login: String) -> Result<(), String> {
    secrets::KeychainStore.delete("Barabachka.IMAP", &login)
}

#[tauri::command]
fn cache_flags(
    host: String,
    port: u16,
    login: String,
    folder: String,
    uid: u32,
    validity: u32,
    unread: Option<bool>,
    starred: Option<bool>,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let account = serde_json::json!([host, port, login]).to_string();
    let raw: String = tx
        .query_row(
            "SELECT payload FROM headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let mut item: Incoming = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let Some(v) = unread {
        item.unread = v;
    }
    if let Some(v) = starred {
        item.starred = v;
    }
    tx.execute(
        "UPDATE headers SET payload=?5 WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
        params![
            account,
            folder,
            validity,
            uid,
            serde_json::to_string(&item).map_err(|e| e.to_string())?
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    local::publish(&db, &app_handle, &account, &folder, validity, uid, "flags")
}
#[tauri::command(async)]
fn backup_cache(app_handle: tauri::AppHandle) -> Result<String, String> {
    let _guard = storage_backup::maintenance_guard()?;
    let path = cache_path(&app_handle)?;
    storage_backup::create_backup_at(&path).map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn search_cache(
    host: String,
    port: u16,
    login: String,
    query: String,
    app_handle: tauri::AppHandle,
) -> Result<Vec<Incoming>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let account = serde_json::json!([host, port, login]).to_string();
    let terms = query
        .split_whitespace()
        .map(|s| format!("\"{}\"*", s.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ");
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let results = {
        let mut stmt=db.prepare("WITH matches AS (SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?1 AND account=?2 UNION SELECT account,folder,validity,uid FROM remote_mime_parts WHERE account=?2 AND is_attachment=1 AND instr(lower(filename),lower(?3))>0 UNION SELECT l.account,l.folder,l.validity,l.uid FROM mail_locations l JOIN attachments a ON a.message_id=l.message_id WHERE l.account=?2 AND instr(lower(a.filename),lower(?3))>0) SELECT h.payload FROM matches m JOIN local_headers h USING(account,folder,validity,uid)").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map(params![terms, account, query.trim()], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|e| e.to_string())?;
        rows.map(|r| {
            serde_json::from_str(&r.map_err(|e| e.to_string())?).map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<Incoming>, String>>()?
    };
    Ok(results)
}

#[derive(Deserialize)]
struct HistoryAttachmentLocation {
    login: String,
    folder: String,
    validity: u32,
    uid: u32,
}

#[derive(Serialize)]
struct HistoryAttachmentEntry {
    login: String,
    folder: String,
    validity: u32,
    uid: u32,
    files: Vec<AttachmentInfo>,
    classifications: Vec<HistoryDocumentKind>,
}

#[derive(Serialize)]
struct HistoryDocumentKind {
    attachment_id: i64,
    kind: String,
    status: String,
}

// Metadata only: do not parse MIME, fetch remote data or read attachment content.
#[tauri::command(async)]
fn contact_history_attachments(
    accounts: Vec<MailPageAccount>,
    locations: Vec<HistoryAttachmentLocation>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<HistoryAttachmentEntry>, String> {
    let db = open_mail_read_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT section,coalesce(filename,'attachment-'||section),mime_type,coalesce(encoded_size,0) FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND is_attachment=1 AND NOT (lower(coalesce(disposition,''))='inline' AND lower(mime_type) LIKE 'image/%') ORDER BY section").map_err(|e|e.to_string())?;
    // Resolve classification only by the actual local attachment ID. Never
    // assign a classification to a remote MIME part by filename or size.
    let mut local_stmt=db.prepare("SELECT a.id,a.filename,a.mime_type,coalesce(length(b.content),length(a.content)),c.kind,c.status FROM mail_locations l JOIN attachments a ON a.message_id=l.message_id LEFT JOIN blob_content b ON b.sha256=a.blob_sha256 LEFT JOIN documents d ON d.attachment_id=a.id LEFT JOIN document_classifications c ON c.document_id=d.id WHERE l.account=?1 AND l.folder=?2 AND l.validity=?3 AND l.uid=?4 AND lower(a.mime_type) NOT LIKE 'image/%' ORDER BY a.part_path").map_err(|e|e.to_string())?;
    let mut result = Vec::new();
    for location in locations.into_iter().take(100) {
        let Some(account) = accounts.iter().find(|a| a.login == location.login) else {
            continue;
        };
        let key = serde_json::json!([account.host, account.port, account.login]).to_string();
        let rows = stmt
            .query_map(
                params![key, location.folder, location.validity, location.uid],
                |r| {
                    Ok(AttachmentInfo {
                        id: None,
                        section: Some(r.get(0)?),
                        filename: r.get(1)?,
                        mime_type: r.get(2)?,
                        size: r.get(3)?,
                        stored: false,
                    })
                },
            )
            .map_err(|e| e.to_string())?;
        let mut files = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let local = local_stmt.query_map(
            params![key, location.folder, location.validity, location.uid],
            |r| {
                let id:i64=r.get(0)?;
                Ok((AttachmentInfo {
                    id:Some(id), filename:r.get(1)?, mime_type:r.get(2)?,
                    size:r.get(3)?, section:None, stored:true,
                }, r.get::<_,Option<String>>(4)?, r.get::<_,Option<String>>(5)?))
            },
        ).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
        let mut classifications=Vec::new();
        // Keep remote parts when the message has not been materialized.
        // For materialized messages, the existing attachment index supplies
        // exact local identities and avoids duplicate remote/local rows.
        if !local.is_empty(){
            files.clear();
            let mut seen=HashSet::new();
            for (file,kind,status) in local{
                let Some(id)=file.id else{continue};
                if !seen.insert(id){continue;}
                if let (Some(kind),Some(status))=(kind,status){
                    classifications.push(HistoryDocumentKind{attachment_id:id,kind,status});
                }
                files.push(file);
            }
        }
        result.push(HistoryAttachmentEntry {
            login: location.login,
            folder: location.folder,
            validity: location.validity,
            uid: location.uid,
            files,
            classifications,
        });
    }
    Ok(result)
}

#[tauri::command(async)]
fn contact_history_page(
    accounts: Vec<MailPageAccount>,
    address: String,
    cursor: Option<UnifiedMailCursor>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<UnifiedMailPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let size = limit.unwrap_or(100).clamp(1, 500) as usize;
    let keys: Vec<String> = accounts
        .iter()
        .map(|a| serde_json::json!([a.host, a.port, a.login]).to_string())
        .collect();
    let logins: std::collections::HashMap<String, String> = keys
        .iter()
        .cloned()
        .zip(accounts.iter().map(|a| a.login.clone()))
        .collect();
    let keys_json = serde_json::to_string(&keys).map_err(|e| e.to_string())?;
    let mut stmt=db.prepare("WITH related AS (SELECT lower(trim(?2)) AS email) SELECT h.payload,h.account,h.folder,h.validity,h.uid,0,h.date_utc FROM local_headers h WHERE h.account IN (SELECT value FROM json_each(?1)) AND (lower(trim(json_extract(h.payload,'$.address'))) IN (SELECT email FROM related) OR EXISTS(SELECT 1 FROM json_each(h.payload,'$.to') WHERE lower(trim(value)) IN (SELECT email FROM related)) OR EXISTS(SELECT 1 FROM json_each(h.payload,'$.cc') WHERE lower(trim(value)) IN (SELECT email FROM related))) AND NOT EXISTS(SELECT 1 FROM missing_mail_locations m WHERE m.account=h.account AND m.folder=h.folder AND m.validity=h.validity AND m.uid=h.uid AND EXISTS(SELECT 1 FROM mail_locations old JOIN mail_locations current ON current.account=old.account AND current.message_id=old.message_id JOIN headers active ON active.account=current.account AND active.folder=current.folder AND active.validity=current.validity AND active.uid=current.uid WHERE old.account=h.account AND old.folder=h.folder AND old.validity=h.validity AND old.uid=h.uid AND NOT EXISTS(SELECT 1 FROM missing_mail_locations gone WHERE gone.account=current.account AND gone.folder=current.folder AND gone.validity=current.validity AND gone.uid=current.uid))) AND (?3 IS NULL OR (h.date_utc,h.account,h.folder,h.validity,h.uid)<(?3,?4,?5,?6,?7)) ORDER BY h.date_utc DESC,h.account DESC,h.folder DESC,h.validity DESC,h.uid DESC LIMIT ?8").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(
            params![
                keys_json,
                address,
                cursor.as_ref().map(|c| c.date_utc),
                cursor.as_ref().map(|c| c.account_key.as_str()),
                cursor.as_ref().map(|c| c.folder.as_str()),
                cursor.as_ref().map(|c| c.validity),
                cursor.as_ref().map(|c| c.uid),
                size + 1
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u32>(3)?,
                    r.get::<_, u32>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut last = None;
    let mut more = false;
    for row in rows {
        let (payload, account_key, folder, validity, uid, starred, date_utc) =
            row.map_err(|e| e.to_string())?;
        if items.len() == size {
            more = true;
            break;
        }
        let mut header: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
        header.preview.clear();
        let login = logins
            .get(&account_key)
            .cloned()
            .ok_or("Unknown cached account")?;
        items.push(UnifiedMailItem {
            account_key: account_key.clone(),
            login,
            header,
        });
        last = Some(UnifiedMailCursor {
            rank: 0,
            starred,
            date_utc,
            account_key,
            folder,
            validity,
            uid,
        });
    }
    Ok(UnifiedMailPage {
        items,
        next_cursor: if more { last } else { None },
    })
}

// Only explicitly selected processing folders may persist full MIME messages.
fn index_remote_parts(
    tx: &rusqlite::Transaction<'_>,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    section: &str,
    part: &imap_proto::BodyStructure<'_>,
) -> Result<(), String> {
    use imap_proto::{BodyStructure, ContentEncoding};
    fn param<'a>(params: &'a imap_proto::BodyParams<'_>, key: &str) -> Option<&'a str> {
        params
            .as_ref()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_ref())
    }
    let (common, other) = match part {
        BodyStructure::Multipart { bodies, .. } => {
            for (i, child) in bodies.iter().enumerate() {
                let next = if section.is_empty() {
                    (i + 1).to_string()
                } else {
                    format!("{section}.{}", i + 1)
                };
                index_remote_parts(tx, account, folder, validity, uid, &next, child)?;
            }
            return Ok(());
        }
        BodyStructure::Basic { common, other, .. }
        | BodyStructure::Text { common, other, .. }
        | BodyStructure::Message { common, other, .. } => (common, other),
    };
    let section = if section.is_empty() { "1" } else { section };
    let filename = common
        .disposition
        .as_ref()
        .and_then(|d| param(&d.params, "filename"))
        .or_else(|| param(&common.ty.params, "name"))
        .map(decode_filename);
    let disposition = common.disposition.as_ref().map(|d| d.ty.as_ref());
    let attachment = filename.is_some()
        || disposition.is_some_and(|d| d.eq_ignore_ascii_case("attachment"))
        || matches!(part, BodyStructure::Message { .. });
    let encoding = match &other.transfer_encoding {
        ContentEncoding::SevenBit => "7bit",
        ContentEncoding::EightBit => "8bit",
        ContentEncoding::Binary => "binary",
        ContentEncoding::Base64 => "base64",
        ContentEncoding::QuotedPrintable => "quoted-printable",
        ContentEncoding::Other(v) => v.as_ref(),
    };
    let mime_type = format!("{}/{}", common.ty.ty, common.ty.subtype).to_ascii_lowercase();
    tx.execute("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,disposition,transfer_encoding,charset,encoded_size,is_attachment) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",params![account,folder,validity,uid,section,mime_type,filename,disposition,encoding,param(&common.ty.params,"charset"),other.octets,attachment]).map_err(|e|e.to_string())?;
    Ok(())
}
fn save_remote_structure(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    structure: &imap_proto::BodyStructure<'_>,
) -> Result<(), String> {
    let mut db = open_cache(path)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
        params![account, folder, validity, uid],
    )
    .map_err(|e| e.to_string())?;
    index_remote_parts(&tx, account, folder, validity, uid, "", structure)?;
    tx.execute("INSERT OR REPLACE INTO remote_message_structure(account,folder,validity,uid,structure) VALUES (?1,?2,?3,?4,?5)",params![account,folder,validity,uid,"indexed-v1"]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

fn folder_keeps_content(
    path: &std::path::Path,
    account: &str,
    folder: &str,
) -> Result<bool, String> {
    let db = open_mail_read_cache(path)?;
    db.query_row("SELECT EXISTS(SELECT 1 FROM settings s JOIN json_each(s.payload) f WHERE s.key='processing-folders' AND json_extract(f.value,'$.account')=?1 AND json_extract(f.value,'$.folder')=?2 AND coalesce(json_extract(f.value,'$.mode'),'process') IN ('store','process'))", params![account,folder], |r|r.get(0)).map_err(|e|e.to_string())
}

fn process_selected_folders(path: &std::path::Path) -> Result<bool, String> {
    if mail_sync::background_yield() { return Ok(true); }
    // Yield background MIME processing while a user MOVE is waiting or executing.
    let mut db = open_cache(path)?;
    let busy:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM settings WHERE key LIKE 'move-queue:%' OR key LIKE 'move-running:%')",[],|r|r.get(0)).map_err(|e|e.to_string())?;
    if busy { return Ok(true); }
    let before=db.total_changes();
    let ids = {
        let mut stmt = db.prepare("SELECT j.message_id FROM processing_jobs j JOIN mail_locations l ON l.message_id=j.message_id LEFT JOIN local_mail lm USING(account,folder,validity,uid) JOIN settings s ON s.key='processing-folders' JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process' AND j.kind='mime' AND j.version=1 AND (j.status='pending' OR (j.status='failed' AND j.attempts<3)) GROUP BY j.message_id ORDER BY max(coalesce(lm.date_utc,0)) DESC,j.message_id LIMIT 2").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    for id in ids {
        if mail_sync::background_yield() { return Ok(true); }
        if let Err(error) = process_mime(&mut db, &id) {
            db.execute("UPDATE processing_jobs SET status='failed',attempts=attempts+1,error=?2 WHERE message_id=?1 AND kind='mime' AND version=1 AND status!='completed'",params![id,error]).map_err(|e|e.to_string())?;
        }
    }
    // Schedule identification only for MIME-completed messages in opted-in folders.
    db.execute(
        "INSERT OR IGNORE INTO processing_jobs(message_id,kind,version)
         SELECT DISTINCT j.message_id,'inn-identification',1 FROM processing_jobs j
         JOIN mail_locations l ON l.message_id=j.message_id
         JOIN settings s ON s.key='processing-folders'
         JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account
           AND json_extract(f.value,'$.folder')=l.folder
         WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process'
           AND j.kind='mime' AND j.version=1 AND j.status='completed'
           AND NOT EXISTS(SELECT 1 FROM processing_jobs existing WHERE existing.message_id=j.message_id AND existing.kind='inn-identification' AND existing.version=1)
         LIMIT 20",
        [],
    )
    .map_err(|e| e.to_string())?;
    identification::process_selected(&mut db)?;
    if !mail_sync::background_yield() {
        document_intel::process_mail_requests(&mut db)?;
    }
    Ok(db.total_changes()!=before)
}

// Keep the extra decoded buffers bounded for ordinary messages. Very large
// messages retain the old sequential decoder to avoid doubling peak RAM.
const MIME_PREDECODE_MAX_RAW: usize = 16 * 1024 * 1024;

struct DecodedAttachment {
    path: String,
    filename: String,
    mime_type: String,
    bytes: Vec<u8>,
}
fn visit_attachment_parts<F>(
    part: &mailparse::ParsedMail<'_>, path: &str, visitor: &mut F,
) -> Result<(), String>
where F: FnMut(&mailparse::ParsedMail<'_>, &str, &str) -> Result<(), String> {
    let disposition = part.get_content_disposition();
    let filename = disposition.params.get("filename").or_else(|| part.ctype.params.get("name"));
    if filename.is_some() || disposition.disposition == mailparse::DispositionType::Attachment {
        visitor(part,path,filename.map(String::as_str).unwrap_or("attachment"))?;
        return Ok(());
    }
    for (index, child) in part.subparts.iter().enumerate() {
        visit_attachment_parts(child, &format!("{path}.{}", index + 1), visitor)?;
    }
    Ok(())
}
fn decode_attachment(part:&mailparse::ParsedMail<'_>,path:&str,filename:&str)->Result<DecodedAttachment,String>{
    Ok(DecodedAttachment{
        path:path.to_owned(),
        filename:decode_filename(filename),
        mime_type:part.ctype.mimetype.clone(),
        bytes:part.get_body_raw().map_err(|e|e.to_string())?,
    })
}
fn insert_attachment(tx:&rusqlite::Transaction<'_>,id:&str,attachment:&DecodedAttachment)->Result<(),String>{
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM attachments WHERE message_id=?1 AND part_path=?2)",
        params![id,attachment.path], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if exists { return Ok(()); }
    let hash = blob_content::store_blob(tx, &attachment.bytes)?;
    tx.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content,blob_sha256) VALUES (?1,?2,?3,?4,NULL,?5)",
        params![id,attachment.path,attachment.filename,attachment.mime_type,hash]).map_err(|e|e.to_string())?;
    Ok(())
}
fn process_mime(db: &mut Connection, id: &str) -> Result<(), String> {
    let done: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM processing_jobs WHERE message_id=?1 AND kind='mime' AND version=1 AND status='completed')", [id], |r|r.get(0)).map_err(|e|e.to_string())?;
    if done { return Ok(()); }

    let _timing=performance::time("mime_processing");
    // Originals are immutable per message ID. Do expensive reads, parsing and
    // normal-sized attachment decoding before acquiring the SQLite writer.
    let raw: Vec<u8> = db.query_row("SELECT raw FROM mail_messages WHERE id=?1", [id], |r|r.get(0)).map_err(|e|e.to_string())?;
    let parsed = mailparse::parse_mail(&raw).map_err(|e|e.to_string())?;
    let mut inline_paths=HashSet::new();
    inline_image_paths(&parsed,"1",&mut inline_paths);
    let inline_json=serde_json::to_string(&inline_paths).map_err(|e|e.to_string())?;
    let prepared=if raw.len()<=MIME_PREDECODE_MAX_RAW {
        let mut items=Vec::new();
        visit_attachment_parts(&parsed,"1",&mut |part,path,filename|{
            items.push(decode_attachment(part,path,filename)?);
            Ok(())
        })?;
        Some(items)
    }else{None};

    let wait=performance::time("mime_write_wait");
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    drop(wait);
    let _write=performance::time("mime_write_transaction");
    // A concurrent foreground/background worker may have finished while we parsed.
    let done: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM processing_jobs WHERE message_id=?1 AND kind='mime' AND version=1 AND status='completed')", [id], |r|r.get(0)).map_err(|e|e.to_string())?;
    if done {return Ok(());}
    if let Some(items)=prepared {
        for item in &items {insert_attachment(&tx,id,item)?;}
    }else{
        visit_attachment_parts(&parsed,"1",&mut |part,path,filename|{
            insert_attachment(&tx,id,&decode_attachment(part,path,filename)?)
        })?;
    }
    tx.execute("INSERT OR REPLACE INTO mail_mime_display_index(message_id,inline_image_paths) VALUES(?1,?2)",params![id,inline_json]).map_err(|e|e.to_string())?;
    tx.execute("UPDATE processing_jobs SET status='completed',error=NULL,attempts=attempts+1 WHERE message_id=?1 AND kind='mime' AND version=1", [id]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    DOCUMENT_ANALYSIS_WAKE.notify_one();
    Ok(())
}

// Presentation-only filtering: preserve all original MIME parts in storage.
fn inline_image_paths(part: &mailparse::ParsedMail<'_>, path: &str, paths: &mut HashSet<String>) {
    if part
        .ctype
        .mimetype
        .to_ascii_lowercase()
        .starts_with("image/")
        && part.get_content_disposition().disposition == mailparse::DispositionType::Inline
        && part.headers.iter().any(|h| {
            h.get_key().eq_ignore_ascii_case("Content-ID") && !h.get_value().trim().is_empty()
        })
    {
        paths.insert(path.to_owned());
    }
    for (index, child) in part.subparts.iter().enumerate() {
        inline_image_paths(child, &format!("{path}.{}", index + 1), paths);
    }
}

#[tauri::command(async)]
fn search_cache_page(
    accounts: Vec<MailPageAccount>,
    query: String,
    filters: Option<search::SearchFilters>,
    cursor: Option<UnifiedMailCursor>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<search::SearchPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut page = search::search_cache_extended(
        &db,
        &accounts,
        &query,
        filters.as_ref(),
        cursor.as_ref(),
        limit.unwrap_or(100),
    )?;
    attach_page_managers(&db, page.items.iter_mut().map(|item| &mut item.header));
    Ok(page)
}

// Only explicitly selected processing folders may persist full MIME messages.

#[derive(Serialize)]
struct AttachmentInfo {
    id: Option<i64>,
    filename: String,
    mime_type: String,
    size: i64,
    section: Option<String>,
    stored: bool,
}

fn list_attachments_at(
    db: &mut Connection,
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    materialize: bool,
) -> Result<Vec<AttachmentInfo>, String> {
    use rusqlite::OptionalExtension;
    // A verified Sent link gives us the original even before IMAP MIME hydration.
    let retained:Option<Vec<u8>>=db.query_row(
        "SELECT o.raw FROM sent_links l JOIN outgoing_operations o USING(operation_id) WHERE l.account=?1 AND l.folder=?2 AND l.validity=?3 AND l.uid=?4 AND o.status='synced'",
        params![account,folder,validity,uid],|r|r.get(0)
    ).optional().map_err(|e|e.to_string())?;
    if let Some(raw)=retained {
        let parsed=mailparse::parse_mail(&raw).map_err(|e|e.to_string())?;
        let mut items=Vec::new();
        visit_attachment_parts(&parsed,"1",&mut |part,part_path,filename|{
            items.push(AttachmentInfo{
                id:None,filename:decode_filename(filename),mime_type:part.ctype.mimetype.clone(),
                size:part.get_body_raw().map(|bytes|bytes.len() as i64).unwrap_or(-1),
                section:Some(format!("local-sent:{part_path}")),stored:true,
            });
            Ok(())
        })?;
        return Ok(items);
    }
    let id: Option<String> = db.query_row("SELECT message_id FROM mail_locations WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4", params![account,folder,validity,uid], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    if let Some(id) = id {
        if materialize && folder_keeps_content(path, account, folder)? {
            process_mime(db, &id)?;
        }
        // New MIME jobs persist inline paths atomically with attachments.
        // Old messages use the previous fallback, and writable reads repair
        // their metadata lazily without touching the original or job status.
        let mut inline_paths = HashSet::new();
        let has_images: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM attachments WHERE message_id=?1 AND lower(mime_type) LIKE 'image/%')", [&id], |r|r.get(0)).map_err(|e|e.to_string())?;
        if has_images {
            let cached:Option<String>=db.query_row("SELECT inline_image_paths FROM mail_mime_display_index WHERE message_id=?1",[&id],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
            if let Some(paths)=cached.and_then(|json|serde_json::from_str::<HashSet<String>>(&json).ok()) {
                inline_paths=paths;
            }else{
                let raw:Vec<u8>=db.query_row("SELECT raw FROM mail_messages WHERE id=?1",[&id],|r|r.get(0)).map_err(|e|e.to_string())?;
                if let Ok(parsed)=mailparse::parse_mail(&raw) {
                    inline_image_paths(&parsed,"1",&mut inline_paths);
                    if materialize {
                        let json=serde_json::to_string(&inline_paths).map_err(|e|e.to_string())?;
                        db.execute("INSERT OR REPLACE INTO mail_mime_display_index(message_id,inline_image_paths) VALUES(?1,?2)",params![id,json]).map_err(|e|e.to_string())?;
                    }
                }
            }
        }
        let mut stmt = db.prepare("SELECT a.id,a.filename,a.mime_type,coalesce(length(b.content),length(a.content)),a.part_path FROM attachments a LEFT JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.message_id=?1 ORDER BY a.part_path").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([id.as_str()], |r| {
                Ok((
                    r.get::<_, String>(4)?,
                    AttachmentInfo {
                        id: Some(r.get(0)?),
                        filename: r.get(1)?,
                        mime_type: r.get(2)?,
                        size: r.get(3)?,
                        section: None,
                        stored: true,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        let local = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if !local.is_empty() {
            return Ok(local
                .into_iter()
                .filter(|(path, _)| !inline_paths.contains(path))
                .map(|(_, item)| item)
                .collect());
        }
    }
    let mut stmt=db.prepare("SELECT section,coalesce(filename,'attachment-'||section),mime_type,coalesce(encoded_size,0) FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND is_attachment=1 AND NOT (lower(coalesce(disposition,''))='inline' AND lower(mime_type) LIKE 'image/%') ORDER BY section").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(params![account, folder, validity, uid], |r| {
            Ok(AttachmentInfo {
                id: None,
                section: Some(r.get(0)?),
                filename: r.get(1)?,
                mime_type: r.get(2)?,
                size: r.get(3)?,
                stored: false,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn list_attachments(
    host: String,
    port: u16,
    login: String,
    folder: String,
    validity: u32,
    uid: u32,
    app_handle: tauri::AppHandle,
) -> Result<Vec<AttachmentInfo>, String> {
    let path = cache_path(&app_handle)?;
    let mut db = open_cache(&path)?;
    let account = serde_json::json!([host, port, login]).to_string();
    list_attachments_at(&mut db, &path, &account, &folder, validity, uid, true)
}

// Quick Look reads a private temporary copy; never execute the attachment.
fn preview_file(filename: &str, content: &[u8]) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let name: String = filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("attachment")
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        let name = if name.is_empty() || name == "." || name == ".." {
            "attachment"
        } else {
            &name
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("barabachka-preview-{}-{stamp}", std::process::id()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| e.to_string())?;
        let path = dir.join(name);
        let result = (|| -> Result<bool, String> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| e.to_string())?;
            file.write_all(content).map_err(|e| e.to_string())?;
            drop(file);
            let status = std::process::Command::new("/usr/bin/qlmanage")
                .arg("-p")
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|e| e.to_string())?;
            if !status.success() {
                return Err("Quick Look preview failed".into());
            }
            Ok(true)
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }
    #[cfg(target_os = "windows")]
    {
        use std::io::Write;
        let name: String = filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("attachment")
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        let name = if name.is_empty() || name == "." || name == ".." {
            "attachment"
        } else {
            &name
        };
        // Opening an attachment must never execute scripts or binaries.
        let extension = std::path::Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        const PREVIEWABLE: &[&str] = &[
            "pdf", "png", "jpg", "jpeg", "gif", "webp", "bmp", "txt", "csv", "rtf",
            "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp",
        ];
        if !PREVIEWABLE.contains(&extension.as_str()) {
            return Err("Предпросмотр этого типа файла недоступен. Сохраните вложение.".into());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("barabachka-preview-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(name);
        let result = (|| -> Result<bool, String> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|e| e.to_string())?;
            file.write_all(content).map_err(|e| e.to_string())?;
            drop(file);
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            let verb: Vec<u16> = "open\0".encode_utf16().collect();
            let mut wide_path: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
            wide_path.push(0);
            let result = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    verb.as_ptr(),
                    wide_path.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if (result as isize) <= 32 {
                let _ = std::fs::remove_dir_all(&dir);
                return Err("Не удалось открыть предпросмотр".into());
            }
            Ok(true)
        })();
        result
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (filename, content);
        Err("Предпросмотр недоступен на этой платформе".into())
    }
}

fn save_exported_file(
    app_handle: &tauri::AppHandle,
    filename: &str,
    content: &[u8],
) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    let name = filename.rsplit(['/', '\\']).next().unwrap_or("attachment");
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = if name.is_empty() || name == "." || name == ".." {
        "attachment"
    } else {
        &name
    };
    let Some(destination) = app_handle
        .dialog()
        .file()
        .set_file_name(name)
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = destination.into_path().map_err(|e| e.to_string())?;
    // Never silently overwrite an existing file.
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(content).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(e.to_string());
    }
    Ok(true)
}


async fn fetch_remote_attachment_bytes(host:&str,port:u16,login:&str,password:&str,folder:&str,validity:u32,uid:u32,section:&str,encoding:&str)->Result<Vec<u8>,String>{
    if !["7bit","8bit","binary","base64","quoted-printable"].contains(&encoding) { return Err("Unsupported transfer encoding".into()); }
    let parts:Vec<u32>=section.split('.').map(|s|s.parse::<u32>().ok().filter(|n|*n>0).ok_or("Invalid MIME section")).collect::<Result<Vec<_>,_>>()?;
    let section_path=parts.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
    let account=serde_json::json!([host,port,login]).to_string();
    let _slot=mail_sync::permit(&account,mail_sync::Lane::Maintenance).await?;
    let tcp=tokio::time::timeout(Duration::from_secs(30),TcpStream::connect((host,port))).await.map_err(|_|"IMAP connect timeout".to_string())?.map_err(|e|e.to_string())?;
    let tls=tokio::time::timeout(Duration::from_secs(30),TlsConnector::new().connect(host,tcp.compat())).await.map_err(|_|"IMAP TLS timeout".to_string())?.map_err(|e|e.to_string())?;
    let mut session=tokio::time::timeout(Duration::from_secs(30),Client::new(tls).login(login,password)).await.map_err(|_|"IMAP login timeout".to_string())?.map_err(|(e,_)|e.to_string())?;
    let result:Result<Vec<u8>,String>=async {
        let mailbox=session.examine(folder).await.map_err(|e|e.to_string())?;
        if mailbox.uid_validity!=Some(validity){return Err("UIDVALIDITY changed".into());}
        let mut stream=session.uid_fetch(uid.to_string(),format!("(UID BODY.PEEK[{section_path}])")).await.map_err(|e|e.to_string())?;
        let path=imap_proto::SectionPath::Part(parts,None);
        let mut data=None;
        while let Some(item)=stream.try_next().await.map_err(|e|e.to_string())? {
            if item.uid==Some(uid) { if let Some(bytes)=item.section(&path){data=Some(bytes.to_vec());} }
        }
        let bytes=data.ok_or("Attachment not found")?;
        if encoding=="base64"||encoding=="quoted-printable" {
            let mut mime=format!("Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: {encoding}\r\n\r\n").into_bytes();
            mime.extend_from_slice(&bytes);
            mailparse::parse_mail(&mime).map_err(|e|e.to_string())?.get_body_raw().map_err(|e|e.to_string())
        } else { Ok(bytes) }
    }.await;
    let _=session.logout().await;
    result
}

#[tauri::command]
async fn export_remote_attachment(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    validity: u32,
    uid: u32,
    section: String,
    preview: Option<bool>,
    app_handle: tauri::AppHandle,
) -> Result<bool, String> {
    let parts = section
        .split('.')
        .map(|s| {
            s.parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("Invalid MIME section")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let section = parts
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".");
    let account = serde_json::json!([host, port, login]).to_string();
    let (filename, encoding): (String, String) = {
        let db = open_cache(&cache_path(&app_handle)?)?;
        db.query_row("SELECT coalesce(filename,'attachment-'||section),coalesce(transfer_encoding,'7bit') FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND section=?5 AND is_attachment=1",params![account,folder,validity,uid,section],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|e|e.to_string())?
    };
    if !["7bit", "8bit", "binary", "base64", "quoted-printable"].contains(&encoding.as_str()) {
        return Err("Unsupported transfer encoding".into());
    }
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|(e, _)| e.to_string())?;
    let mailbox = session.examine(&folder).await.map_err(|e| e.to_string())?;
    if mailbox.uid_validity != Some(validity) {
        return Err("UIDVALIDITY changed".into());
    }
    let content = {
        let mut stream = session
            .uid_fetch(uid.to_string(), format!("(UID BODY.PEEK[{section}])"))
            .await
            .map_err(|e| e.to_string())?;
        let path = imap_proto::SectionPath::Part(parts, None);
        let mut data = None;
        while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
            if item.uid == Some(uid) {
                if let Some(bytes) = item.section(&path) {
                    data = Some(bytes.to_vec());
                }
            }
        }
        let bytes = data.ok_or("Attachment not found")?;
        if encoding == "base64" || encoding == "quoted-printable" {
            let mut mime=format!("Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: {encoding}\r\n\r\n").into_bytes();
            mime.extend_from_slice(&bytes);
            mailparse::parse_mail(&mime)
                .map_err(|e| e.to_string())?
                .get_body_raw()
                .map_err(|e| e.to_string())?
        } else {
            bytes
        }
    };
    let _ = session.logout().await;
    tokio::task::spawn_blocking(move || {
        if preview.unwrap_or(false) {
            preview_file(&filename, &content)
        } else {
            save_exported_file(&app_handle, &filename, &content)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// Resolve the exact MIME part from the immutable, SMTP-confirmed original.
fn local_sent_attachment_at(db:&Connection,operation_id:&str,part_path:&str)->Result<DecodedAttachment,String>{
    let raw:Vec<u8>=db.query_row(
        "SELECT raw FROM outgoing_operations WHERE operation_id=?1 AND status IN ('accepted','append_pending','synced')",
        params![operation_id],|r|r.get(0)
    ).map_err(|e|e.to_string())?;
    let parsed=mailparse::parse_mail(&raw).map_err(|e|e.to_string())?;
    let mut found=None;
    visit_attachment_parts(&parsed,"1",&mut |part,path,filename|{
        if path==part_path {found=Some(decode_attachment(part,path,filename)?);}
        Ok(())
    })?;
    found.ok_or_else(||"Local attachment not found".into())
}

#[tauri::command]
async fn export_local_sent_attachment(operation_id:String,part_path:String,preview:Option<bool>,app_handle:tauri::AppHandle)->Result<bool,String>{
    tokio::task::spawn_blocking(move || {
        let db=open_mail_read_cache(&cache_path(&app_handle)?)?;
        let file=local_sent_attachment_at(&db,&operation_id,&part_path)?;
        drop(db);
        if preview.unwrap_or(false) {preview_file(&file.filename,&file.bytes)}
        else {save_exported_file(&app_handle,&file.filename,&file.bytes)}
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
async fn preview_local_sent_attachment(operation_id:String,part_path:String,app_handle:tauri::AppHandle)->Result<Vec<u8>,String>{
    tokio::task::spawn_blocking(move || {
        let db=open_mail_read_cache(&cache_path(&app_handle)?)?;
        let file=local_sent_attachment_at(&db,&operation_id,&part_path)?;
        if file.bytes.len()>16777216 || !["application/pdf","image/png","image/jpeg","image/gif","image/webp"].contains(&file.mime_type.to_lowercase().as_str()){
            return Err("Unsupported preview type or size".into());
        }
        Ok(file.bytes)
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
async fn preview_attachment_bytes(
    id: i64,
    app_handle: tauri::AppHandle,
) -> Result<Vec<u8>, String> {
    tokio::task::spawn_blocking(move || {
        let db = open_cache(&cache_path(&app_handle)?)?;
        db.query_row(
            "SELECT coalesce(b.content,a.content) FROM attachments a LEFT JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.id=?1 AND coalesce(length(b.content),length(a.content))<=16777216 AND lower(a.mime_type) IN ('application/pdf','image/png','image/jpeg','image/gif','image/webp')",
            [id], |r| r.get::<_,Vec<u8>>(0)
        ).map_err(|e|e.to_string())
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
async fn export_attachment(
    id: i64,
    preview: Option<bool>,
    app_handle: tauri::AppHandle,
) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        let db = open_cache(&cache_path(&app_handle)?)?;
        let (filename, content): (String, Vec<u8>) = db
            .query_row(
                "SELECT a.filename,coalesce(b.content,a.content) FROM attachments a LEFT JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        drop(db);
        if preview.unwrap_or(false) {
            preview_file(&filename, &content)
        } else {
            save_exported_file(&app_handle, &filename, &content)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// Clear dispatch guards only when the exact original has been linked to its destination.
fn reconcile_pending_original(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    raw: &[u8],
) -> Result<bool, String> {
    let mut db = open_cache(path)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let hash = ocr::sha256_hex(raw);
    let id: Option<String> = {
        let mut stmt = tx
            .prepare(
                "SELECT p.message_id, m.raw FROM pending_mail_moves p JOIN mail_messages m ON m.id=p.message_id WHERE p.account=?1 AND p.target_folder=?2 AND m.account=p.account AND m.content_hash=?3",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query_map(params![account, folder, hash], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|e| e.to_string())?;
        let mut found = None;
        while let Some(row) = rows.next() {
            let (candidate_id, candidate_raw) = row.map_err(|e| e.to_string())?;
            if candidate_raw.as_slice() == raw {
                found = Some(candidate_id);
                break;
            }
        }
        found
    };
    if let Some(id) = id {
        tx.execute("INSERT OR REPLACE INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,?2,?3,?4,?5)",params![account,folder,validity,uid,id]).map_err(|e|e.to_string())?;

        tx.execute("DELETE FROM pending_mail_moves WHERE account=?1 AND target_folder=?2 AND message_id=?3",params![account,folder,id]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        return Ok(true);
    }
    Ok(false)
}

fn pending_message_searches(
    path: &std::path::Path,
    account: &str,
    folder: &str,
) -> Result<Vec<String>, String> {
    use mailparse::MailHeaderMap;
    let db = open_cache(path)?;
    let mut stmt=db.prepare("SELECT DISTINCT m.raw FROM pending_mail_moves p JOIN mail_messages m ON m.id=p.message_id WHERE p.account=?1 AND p.target_folder=?2").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(params![account, folder], |r| r.get::<_, Vec<u8>>(0))
        .map_err(|e| e.to_string())?;
    let mut ids = Vec::new();
    for row in rows {
        let raw = row.map_err(|e| e.to_string())?;
        if let Ok(parsed) = mailparse::parse_mail(&raw) {
            if let Some(id) = parsed.headers.get_first_value("Message-ID") {
                if !id.is_empty()
                    && id.len() < 998
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
                {
                    ids.push(format!("HEADER Message-ID \"{}\"", id));
                    continue;
                }
            }
            // Without a usable Message-ID, use the original RFC822 size as a candidate filter.
            // Exact byte equality is still required before restoring any link.
            ids.push(format!(
                "LARGER {} SMALLER {}",
                raw.len().saturating_sub(1),
                raw.len().saturating_add(1)
            ));
        }
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn save_raw(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    raw: &[u8],
) -> Result<(), String> {
    let mut db = open_cache(path)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let id = mail_identity::find_or_insert_message(&tx, account, raw)?;
    tx.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(account,folder,validity,uid) DO UPDATE SET message_id=excluded.message_id WHERE mail_locations.message_id IS NOT excluded.message_id",params![account,folder,validity,uid,id]).map_err(|e|e.to_string())?;

    tx.execute(
        "DELETE FROM pending_mail_moves WHERE account=?1 AND target_folder=?2 AND message_id=?3",
        params![account, folder, id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO processing_jobs(message_id,kind) VALUES (?1,'mime')",
        [id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    mail_sync::finish_recent_original(account,folder,validity,uid);
    MIME_ANALYSIS_WAKE.notify_one();
    Ok(())
}
#[tauri::command]
async fn mark_star(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    uid: u32,
    validity: u32,
    starred: bool,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|(e, _)| e.to_string())?;
    let mailbox = session.select(&folder).await.map_err(|e| e.to_string())?;
    if mailbox.uid_validity != Some(validity) {
        return Err("UIDVALIDITY changed".into());
    }
    {
        let mut results = session
            .uid_store(
                uid.to_string(),
                if starred {
                    "+FLAGS.SILENT (\\Flagged)"
                } else {
                    "-FLAGS.SILENT (\\Flagged)"
                },
            )
            .await
            .map_err(|e| e.to_string())?;
        while results
            .try_next()
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {}
    }
    let _ = session.logout().await;
    cache_flags(
        host,
        port,
        login,
        folder,
        uid,
        validity,
        None,
        Some(starred),
        app_handle,
    )
}

#[tauri::command]
async fn mark_answered(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    uid: u32,
    validity: u32,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|(e, _)| e.to_string())?;
    let mailbox = session.select(&folder).await.map_err(|e| e.to_string())?;
    if mailbox.uid_validity != Some(validity) {
        return Err("UIDVALIDITY changed".into());
    }
    {
        let mut results = session
            .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Answered)")
            .await
            .map_err(|e| e.to_string())?;
        while results
            .try_next()
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {}
    }
    let _ = session.logout().await;
    let db = open_cache(&cache_path(&app_handle)?)?;
    let account = serde_json::json!([host, port, login]).to_string();
    db.execute("UPDATE headers SET payload=json_set(payload,'$.answered',json('true')) WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,folder,validity,uid]).map_err(|e|e.to_string())?;
    local::publish(&db, &app_handle, &account, &folder, validity, uid, "flags")
}

fn has_raw(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
) -> Result<bool, String> {
    let db = open_mail_read_cache(path)?;
    db.query_row("SELECT EXISTS(SELECT 1 FROM mail_locations l JOIN mail_messages m ON m.id=l.message_id WHERE l.account=?1 AND l.folder=?2 AND l.validity=?3 AND l.uid=?4 AND m.account=l.account)",params![account,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())
}

// Durable UI projection: never assign a synthetic IMAP UID to a destination.
#[cfg(test)]
mod persistent_processing_tests {
    use super::*;
    #[test]
    fn compact_segment_ranges_roundtrip_and_reject_invalid_cache(){
        for text in ["","\n","\r\n","Ответ\r\n\r\n> Вопрос\r\n-- \r\nПодпись\r\n","Ответ\n> Вопрос\nОтвет 2\n> Вопрос 2\n","emoji 😀\n\n-- \nПодпись"]{
            let payload=encode_segment_ranges(text).unwrap();
            let decoded=decode_segment_ranges(text,&payload).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(),serde_json::to_value(split_mail_text(text)).unwrap());
        }
        let text=format!("Ответ клиенту\n> {}","длинная цитата ".repeat(10000));
        let compact=encode_segment_ranges(&text).unwrap();
        let old=serde_json::to_string(&split_mail_text(&text)).unwrap();
        assert!(compact.len()<old.len()/100);
        assert!(decode_segment_ranges("текст",r#"[{"kind":"body","lines":0}]"#).is_none());
        assert!(decode_segment_ranges("текст",r#"[{"kind":"body","lines":2}]"#).is_none());
        assert!(decode_segment_ranges("текст\nещё",r#"[{"kind":"body","lines":1}]"#).is_none());
    }

    #[test]
    fn legacy_and_compact_segment_cache_keep_same_visible_text(){
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path=std::env::temp_dir().join(format!("barabachka-segment-cache-{}-{stamp}.sqlite3",std::process::id()));
        let account="local-test";
        let db=open_cache(&path).unwrap();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',1,1,'{}',0)",[account]).unwrap();
        let body=MailBody{text:"Ответ\r\n> Прежняя переписка".into(),html:Some("<p>Ответ</p>".into())};
        save_body(&path,account,"INBOX",1,1,&body).unwrap();
        assert_eq!(db.query_row("SELECT parser_version FROM mail_body_segments",[],|r|r.get::<_,i64>(0)).unwrap(),SEGMENT_CACHE_VERSION);
        let fresh=hydrate_mail_at(&path,account,"INBOX",1,1).unwrap();
        db.execute("UPDATE mail_body_segments SET parser_version=3,payload=?1",[serde_json::to_string(&split_mail_text(&body.text)).unwrap()]).unwrap();
        let old=hydrate_mail_at(&path,account,"INBOX",1,1).unwrap();
        assert_eq!(serde_json::to_value(fresh.segments).unwrap(),serde_json::to_value(old.segments).unwrap());
        assert_eq!(old.text,body.text);
        assert_eq!(old.html,body.html);
        db.execute("UPDATE mail_body_segments SET parser_version=4,payload='broken'",[]).unwrap();
        let fallback=hydrate_mail_at(&path,account,"INBOX",1,1).unwrap();
        assert_eq!(serde_json::to_value(fallback.segments).unwrap(),serde_json::to_value(split_mail_text(&body.text)).unwrap());
        drop(db);
        let _=std::fs::remove_file(&path);
    }

    #[test]
    fn dialog_segments_preserve_own_signature_and_nested_quotes() {
        let text = "Принято\n14.12.2026 13:09, Клиент пишет:\n> Ответ\n>> Запрос\n-- \nМоя подпись";
        let blocks = split_mail_text(text);
        assert_eq!(
            blocks.iter().map(|b| b.kind.as_str()).collect::<Vec<_>>(),
            vec!["body", "quote", "signature"]
        );
        assert_eq!(
            blocks
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            text
        );
        let blocks = split_mail_text("Ответ\n-- \nПодпись\nOn Monday someone wrote:\n> Запрос");
        assert_eq!(
            blocks.iter().map(|b| b.kind.as_str()).collect::<Vec<_>>(),
            vec!["body", "signature", "quote"]
        );
    }

    fn segment_kinds(text: &str) -> Vec<String> {
        split_mail_text(text)
            .into_iter()
            .map(|segment| segment.kind)
            .collect()
    }

    #[test]
    fn compact_segments_hide_russian_forwarded_thread_and_keep_own_text() {
        let text = "накладная во вложении !\n\n---------- Пересылаемое сообщение ----------\nКому: Иван\nТема: Счёт\nДата: 12.12.2026\nПредыдущий текст\n-- \nПодпись";
        let blocks = split_mail_text(text);
        assert_eq!(blocks[0].kind, "body");
        assert_eq!(blocks[0].text, "накладная во вложении !\n");
        assert!(blocks.iter().skip(1).all(|block| block.kind == "quote"));
        assert_eq!(
            blocks
                .iter()
                .map(|block| block.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            text
        );
    }

    #[test]
    fn compact_segments_recognize_english_reply_headers_and_quotes() {
        let text = "Please see the attached invoice.\n\nOn Mon, Jan 1, 2026 at 10:00 Alice <alice@example.test> wrote:\n> Previous question\n>> Nested quote\n> > Another nested quote";
        assert_eq!(segment_kinds(text), vec!["body", "quote"]);
        let blocks = split_mail_text(text);
        assert_eq!(blocks[0].text, "Please see the attached invoice.\n");
        assert!(blocks[1].text.contains("Previous question"));
        assert!(blocks[1].text.contains("Nested quote"));
    }

    #[test]
    fn compact_segments_recognize_header_blocks_without_a_separator() {
        let text = "Смотрите ниже\n\nКому: Иван\nТема: Счёт\nДата: 12.12.2026\nСтарый текст";
        assert_eq!(segment_kinds(text), vec!["body", "quote"]);
        let english = "See below\n\nFrom: Alice\nSent: Monday\nTo: Bob\nSubject: Hello\nOld text";
        assert_eq!(segment_kinds(english), vec!["body", "quote"]);
    }

    #[test]
    fn compact_segments_preserve_inline_answers_between_quotes() {
        let text = "Ответил по пунктам ниже.\nИван писал:\n> Вопрос 1\nОтвет 1\n> Вопрос 2\nОтвет 2";
        assert_eq!(
            segment_kinds(text),
            vec!["body", "quote", "body", "quote", "body"]
        );
        let bodies = split_mail_text(text)
            .into_iter()
            .filter(|segment| segment.kind == "body")
            .map(|segment| segment.text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(bodies.contains("Ответ 1"));
        assert!(bodies.contains("Ответ 2"));
    }

    #[test]
    fn compact_segments_keep_ordinary_separators_labels_and_company_names() {
        let text = "Первый абзац\n---\nВторой абзац\n-\nТема\nООО Ромашка\nЕщё текст";
        let blocks = split_mail_text(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind, "body");
        assert_eq!(blocks[0].text, text);
    }

    #[test]
    fn compact_segments_handle_no_quote_attachment_only_and_signatures() {
        assert_eq!(segment_kinds(""), Vec::<String>::new());
        assert_eq!(segment_kinds("Только текст письма"), vec!["body"]);
        let signature = "Текст письма\n-- \nИван\nООО Ромашка";
        assert_eq!(segment_kinds(signature), vec!["body", "signature"]);
        let mobile = "Текст письма\nSent from my iPhone";
        assert_eq!(segment_kinds(mobile), vec!["body", "signature"]);
    }

    #[test]
    fn compact_segments_recognize_russian_pishet_and_nested_quotes() {
        let text = "Ответ\n12.12.2026, Иван пишет:\n> Вопрос\n>> Вложенный вопрос\n-- \nМоя подпись";
        assert_eq!(
            segment_kinds(text),
            vec!["body", "quote", "signature"]
        );
    }

    #[test]
    fn dialog_index_cascades_on_move_and_rebuilds_at_destination() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-thread-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut item:Incoming=serde_json::from_value(serde_json::json!({"account":"a","key":"k","sender":"Test","address":"test@example.test","subject":"Test","date":"","unread":false,"starred":false,"folder":"INBOX","uid":1,"validity":1,"message_id":"<child@example.test>","references":"<root@example.test>"})).unwrap();
        save_header(&path, "a", &item).unwrap();
        save_body(
            &path,
            "a",
            "INBOX",
            1,
            1,
            &MailBody {
                text: "Hello".into(),
                html: None,
            },
        )
        .unwrap();
        {
            let db = open_cache(&path).unwrap();
            assert_eq!(
                db.query_row("SELECT count(*) FROM mail_thread_keys", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                2
            );
            db.execute(
                "DELETE FROM headers WHERE account='a' AND folder='INBOX'",
                [],
            )
            .unwrap();
            db.execute(
                "DELETE FROM bodies WHERE account='a' AND folder='INBOX'",
                [],
            )
            .unwrap();
            assert_eq!(
                db.query_row("SELECT count(*) FROM mail_thread_keys", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
            assert_eq!(
                db.query_row("SELECT count(*) FROM mail_body_segments", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        item.folder = "Orders".into();
        item.uid = 7;
        item.validity = 2;
        save_header(&path, "a", &item).unwrap();
        let db = open_cache(&path).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_thread_keys WHERE folder='Orders' AND uid=7",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    const RAW: &[u8] = b"From: sender@example.test\r\nSubject: Test\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=test\r\n\r\n--test\r\nContent-Type: text/plain\r\n\r\nHello\r\n--test\r\nContent-Type: application/octet-stream; name=sample.bin\r\nContent-Disposition: attachment; filename=sample.bin\r\nContent-Transfer-Encoding: base64\r\n\r\nYWJj\r\n--test--\r\n";

    #[test]
    fn pending_move_recovery_requires_exact_original_and_preserves_index_policy() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-recovery-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save_raw(&path, "account", "INBOX", 1, 42, RAW).unwrap();
        {
            let db = open_cache(&path).unwrap();
            db.execute("INSERT INTO pending_mail_moves(account,source_folder,source_validity,source_uid,target_folder,message_id) SELECT account,folder,validity,uid,'Orders',message_id FROM mail_locations",[]).unwrap();
            db.execute("DELETE FROM mail_locations", []).unwrap();
        }
        assert_eq!(
            pending_message_searches(&path, "account", "Orders").unwrap(),
            vec![format!(
                "LARGER {} SMALLER {}",
                RAW.len() - 1,
                RAW.len() + 1
            )]
        );
        assert!(!reconcile_pending_original(&path, "account", "Other", 2, 7, RAW).unwrap());
        assert!(
            !reconcile_pending_original(&path, "account", "Orders", 2, 7, b"different").unwrap()
        );
        assert!(reconcile_pending_original(&path, "account", "Orders", 2, 7, RAW).unwrap());
        let db = open_cache(&path).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_messages", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM pending_mail_moves", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_locations WHERE folder='Orders' AND uid=7",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert!(!folder_keeps_content(&path, "account", "Orders").unwrap());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn remote_mime_index_uses_server_section_numbers() {
        let response = b"* 1 FETCH (BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 5 1)(\"APPLICATION\" \"PDF\" (\"NAME\" \"order.pdf\") NIL NIL \"BASE64\" 100 NIL (\"ATTACHMENT\" (\"FILENAME\" \"order.pdf\"))) \"MIXED\"))\r\n";
        let (_, parsed) = imap_proto::Response::from_bytes(response).unwrap();
        let imap_proto::Response::Fetch(_, attrs) = parsed else {
            panic!("expected FETCH");
        };
        let structure = attrs
            .iter()
            .find_map(|a| match a {
                imap_proto::AttributeValue::BodyStructure(s) => Some(s),
                _ => None,
            })
            .unwrap();
        let path = std::env::temp_dir().join(format!(
            "barabachka-mime-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save_remote_structure(&path, "account", "INBOX", 1, 1, structure).unwrap();
        save_remote_structure(&path, "account", "INBOX", 1, 1, structure).unwrap();
        let db = open_cache(&path).unwrap();
        let row: (String, String, i64) = db
            .query_row(
                "SELECT section,filename,encoded_size FROM remote_mime_parts WHERE is_attachment=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, ("2".into(), "order.pdf".into(), 100));
        assert_eq!(
            db.query_row("SELECT count(*) FROM remote_mime_parts", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM raw_messages", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn header_paperclip_is_available_before_body_or_attachment_download() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-header-paperclip-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let db=open_cache(&path).unwrap();
            for uid in 1..=4 {
                db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('account','INBOX',1,?1,'{}',0)",[uid]).unwrap();
            }
            db.execute("INSERT INTO remote_message_structure VALUES('account','INBOX',1,1,'indexed-v1'),('account','INBOX',1,2,'indexed-v1'),('account','INBOX',1,3,'indexed-v1')",[]).unwrap();
            db.execute("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,disposition,is_attachment) VALUES('account','INBOX',1,1,'2','application/pdf','request.pdf','attachment',1),('account','INBOX',1,2,'2','image/png','logo.png','inline',1),('account','INBOX',1,3,'1','text/plain',NULL,NULL,0)",[]).unwrap();
        }
        let db=open_cache(&path).unwrap();
        let flag=|uid:i64|db.query_row("SELECT json_extract(payload,'$.has_attachment') FROM local_headers WHERE account='account' AND folder='INBOX' AND uid=?1",[uid],|r|r.get::<_,Option<bool>>(0)).unwrap();
        assert_eq!(flag(1),Some(true));
        assert_eq!(flag(2),Some(false));
        assert_eq!(flag(3),Some(false));
        assert_eq!(flag(4),None);
        for table in ["bodies","raw_messages","attachments"] {
            assert_eq!(db.query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap(),0);
        }
        drop(db);
        let _=std::fs::remove_file(&path);
    }

    #[test]
    fn index_only_metadata_survives_reopen_without_binary_storage() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-index-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let db = open_cache(&path).unwrap();
            db.execute(
                "INSERT INTO remote_message_structure VALUES('account','Orders',7,42,'indexed-v1')",
                [],
            )
            .unwrap();
            db.execute("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,encoded_size,is_attachment) VALUES('account','Orders',7,42,'2','application/pdf','order.pdf',1000000,1)",[]).unwrap();
        }
        process_selected_folders(&path).unwrap();
        let db = open_cache(&path).unwrap();
        for table in [
            "raw_messages",
            "mail_messages",
            "attachments",
            "documents",
            "processing_jobs",
        ] {
            assert_eq!(
                db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            db.query_row(
                "SELECT filename FROM remote_mime_parts WHERE folder='Orders' AND uid=42",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "order.pdf"
        );
        assert!(!folder_keeps_content(&path, "account", "Orders").unwrap());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn compaction_preserves_retained_original_and_attachment() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-vacuum-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save_raw(&path, "account", "INBOX", 1, 1, RAW).unwrap();
        let mut db = open_cache(&path).unwrap();
        let id: String = db
            .query_row("SELECT id FROM mail_messages", [], |r| r.get(0))
            .unwrap();
        process_mime(&mut db, &id).unwrap();
        db.execute_batch("CREATE TABLE vacuum_fixture(data BLOB); INSERT INTO vacuum_fixture VALUES(zeroblob(1048576)); DROP TABLE vacuum_fixture;").unwrap();
        let before: i64 = db
            .query_row("PRAGMA freelist_count", [], |r| r.get(0))
            .unwrap();
        assert!(before > 0);
        db.execute_batch("VACUUM").unwrap();
        assert_eq!(
            db.query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT raw FROM mail_messages WHERE id=?1", [&id], |r| r
                .get::<_, Vec<u8>>(0))
                .unwrap(),
            RAW
        );
        assert_eq!(
            db.query_row(
                "SELECT coalesce(b.content,a.content) FROM attachments a LEFT JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.message_id=?1",
                [&id],
                |r| r.get::<_, Vec<u8>>(0)
            )
            .unwrap(),
            b"abc"
        );
        assert_eq!(
            db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_database_upgrade_preserves_originals_and_settings() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-upgrade-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("CREATE TABLE raw_messages(account TEXT,folder TEXT,validity INTEGER,uid INTEGER,raw BLOB NOT NULL,PRIMARY KEY(account,folder,validity,uid)); CREATE TABLE settings(key TEXT PRIMARY KEY,payload TEXT NOT NULL); INSERT INTO settings VALUES('test-setting','preserved');").unwrap();
            db.execute(
                "INSERT INTO raw_messages VALUES('account','INBOX',1,1,?1)",
                [RAW],
            )
            .unwrap();
            db.execute(
                "INSERT INTO raw_messages VALUES('account','Archive',1,2,?1)",
                [RAW],
            )
            .unwrap();
        }
        for _ in 0..2 {
            let db = open_cache(&path).unwrap();
            for (table, expected) in [
                ("storage_migrations", commercial_memory::SCHEMA_VERSION),
                ("mail_messages", 1),
                ("mail_locations", 2),
                ("raw_messages", 0),
                ("processing_jobs", 1),
            ] {
                assert_eq!(
                    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                        .unwrap(),
                    expected
                );
            }
            assert_eq!(
                db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                commercial_memory::SCHEMA_VERSION
                );
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM pragma_table_info('headers') WHERE name='date_utc'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
                1
            );
            assert_eq!(
                db.query_row("SELECT raw FROM mail_messages", [], |r| r
                    .get::<_, Vec<u8>>(0))
                    .unwrap(),
                RAW
            );
            assert_eq!(
                db.query_row(
                    "SELECT payload FROM settings WHERE key='test-setting'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "preserved"
            );
            assert_eq!(
                db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                    .unwrap(),
                "ok"
            );
            assert_eq!(
                db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
                0
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn moved_original_reconciles_after_database_reopen() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-move-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let account = r#"["example.test",993,"sender@example.test"]"#;
        save_raw(&path, account, "INBOX", 1, 1, RAW).unwrap();
        let id: String = {
            let mut db = open_cache(&path).unwrap();
            let id: String = db
                .query_row("SELECT id FROM mail_messages", [], |r| r.get(0))
                .unwrap();
            process_mime(&mut db, &id).unwrap();
            db.execute("INSERT INTO pending_mail_moves(account,source_folder,source_validity,source_uid,target_folder,message_id) VALUES(?1,'INBOX',1,1,'Archive',?2)",params![account,id]).unwrap();
            db.execute("DELETE FROM mail_locations WHERE folder='INBOX'", [])
                .unwrap();
            id
        };
        save_raw(&path, account, "Other", 2, 3, RAW).unwrap();
        let db = open_cache(&path).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM pending_mail_moves", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        save_raw(&path, account, "Archive", 2, 42, RAW).unwrap();
        let actual:String=db.query_row("SELECT message_id FROM mail_locations WHERE folder='Archive' AND validity=2 AND uid=42",[],|r|r.get(0)).unwrap();
        assert_eq!(actual, id);
        assert_eq!(
            db.query_row("SELECT count(*) FROM pending_mail_moves", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM attachments WHERE message_id=?1",
                [&id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            0
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cleanup_preview_protects_shared_processed_and_retained_messages() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-cleanup-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let account = r#"["example.test",993,"sender@example.test"]"#;
        save_raw(&path, account, "INBOX", 1, 1, RAW).unwrap();
        let db = open_cache(&path).unwrap();
        let count = || {
            db.query_row(&format!("SELECT count(*) {RECLAIMABLE_RAW}"), [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        assert_eq!(count(), 0);
        db.execute(
            "INSERT INTO remote_message_structure VALUES(?1,'INBOX',1,1,'indexed-v1')",
            [account],
        )
        .unwrap();
        assert_eq!(count(), 1);
        let selection =
            serde_json::json!([{"account":account,"folder":"INBOX","mode":"store"}]).to_string();
        db.execute(
            "INSERT INTO settings VALUES('processing-folders',?1)",
            [selection],
        )
        .unwrap();
        assert_eq!(count(), 0);
        db.execute("DELETE FROM settings WHERE key='processing-folders'", [])
            .unwrap();
        save_raw(&path, account, "Archive", 1, 2, RAW).unwrap();
        assert_eq!(count(), 0);
        db.execute("DELETE FROM mail_locations WHERE folder='Archive'", [])
            .unwrap();
        assert_eq!(count(), 1);
        let id: String = db
            .query_row("SELECT id FROM mail_messages", [], |r| r.get(0))
            .unwrap();
        let mut worker = open_cache(&path).unwrap();
        process_mime(&mut worker, &id).unwrap();
        assert_eq!(count(), 0);
        drop(worker);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn flag_updates_preserve_search_index() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-flags-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = open_cache(&path).unwrap();
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload) VALUES('a','INBOX',1,1,?1)",
            [r#"{"subject":"original","starred":false,"unread":true}"#],
        )
        .unwrap();
        let rowid: i64 = db
            .query_row("SELECT rowid FROM mail_search", [], |r| r.get(0))
            .unwrap();
        let changes = db.total_changes();
        db.execute("UPDATE headers SET payload=json_set(payload,'$.starred',json('true'),'$.unread',json('false'))",[]).unwrap();
        // One header update plus one projection revision, no FTS rewrite.
        assert_eq!(db.total_changes() - changes, 2);
        assert_eq!(
            db.query_row("SELECT revision FROM local_mail", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            db.query_row(
                "SELECT rowid FROM mail_search WHERE mail_search MATCH 'original'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            rowid
        );
        db.execute(
            "UPDATE headers SET payload=json_set(payload,'$.subject','replacement')",
            [],
        )
        .unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_search WHERE mail_search MATCH 'replacement'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_search WHERE mail_search MATCH 'original'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn selected_folder_processing_is_persistent_and_idempotent() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-test-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let account = r#"["example.test",993,"sender@example.test"]"#;
        save_raw(&path, account, "INBOX", 1, 1, RAW).unwrap();
        save_raw(&path, account, "Archive", 1, 2, RAW).unwrap();
        process_selected_folders(&path).unwrap();
        let db = open_cache(&path).unwrap();
        let count = |table: &str| -> i64 {
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count("storage_migrations"), commercial_memory::SCHEMA_VERSION);
        assert_eq!(count("raw_messages"), 0);
        assert_eq!(count("mail_messages"), 1);
        assert_eq!(count("mail_locations"), 2);
        assert_eq!(count("attachments"), 0);
        assert!(!folder_keeps_content(&path, account, "INBOX").unwrap());
        let store=serde_json::json!([{"account":account,"folder":"INBOX","mode":"store"},{"account":account,"folder":"Archive","mode":"unknown"}]).to_string();
        db.execute(
            "INSERT INTO settings(key,payload) VALUES('processing-folders',?1)",
            [store],
        )
        .unwrap();
        assert!(folder_keeps_content(&path, account, "INBOX").unwrap());
        assert!(!folder_keeps_content(&path, account, "Archive").unwrap());
        process_selected_folders(&path).unwrap();
        assert_eq!(count("attachments"), 0);
        let selection = serde_json::json!([{"account":account,"folder":"INBOX"}]).to_string();
        db.execute(
            "UPDATE settings SET payload=?1 WHERE key='processing-folders'",
            [selection],
        )
        .unwrap();
        process_selected_folders(&path).unwrap();
        process_selected_folders(&path).unwrap();
        assert_eq!(count("attachments"), 1);
        assert_eq!(count("documents"), 1);
        let bytes: Vec<u8> = db
            .query_row("SELECT coalesce(b.content,a.content) FROM attachments a LEFT JOIN blob_content b ON b.sha256=a.blob_sha256", [], |r| r.get(0))
            .unwrap();
        assert_eq!(bytes, b"abc");
        let attempts: i64 = db
            .query_row(
                "SELECT attempts FROM processing_jobs WHERE kind='mime'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 1);
        let violations: i64 = db
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(violations, 0);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}

#[tauri::command(async)]
fn crm_contact(
    address: String,
    app_handle: tauri::AppHandle,
) -> Result<Vec<serde_json::Value>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT json_object('inn',o.inn,'name',o.name,'ogrn',o.ogrn,'address',o.address,'contacts',(SELECT json_group_array(c2.email) FROM contacts c2 JOIN organization_contacts oc2 ON oc2.contact_id=c2.id WHERE oc2.organization_id=o.id),'invoices',(SELECT json_group_array(json_object('number',i.number,'date',r.invoice_date,'total',r.total_minor)) FROM invoice_revisions r JOIN invoices i ON i.id=r.invoice_id WHERE r.buyer_id=o.id)) FROM organizations o JOIN organization_contacts oc ON oc.organization_id=o.id JOIN contacts c ON c.id=oc.contact_id WHERE c.email=?1").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([address.trim().to_lowercase()], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.map(|r| serde_json::from_str(&r.map_err(|e| e.to_string())?).map_err(|e| e.to_string()))
        .collect()
}

#[tauri::command(async)]
fn crm_invoice_mail(
    inn: String,
    number: String,
    accounts: Vec<MailPageAccount>,
    app_handle: tauri::AppHandle,
) -> Result<Option<UnifiedMailItem>, String> {
    use rusqlite::OptionalExtension;
    let db = open_cache(&cache_path(&app_handle)?)?;
    let keys: Vec<String> = accounts
        .iter()
        .map(|a| serde_json::json!([a.host, a.port, a.login]).to_string())
        .collect();
    let keys_json = serde_json::to_string(&keys).map_err(|e| e.to_string())?;
    let row:Option<(String,String)>=db.query_row("SELECT h.payload,h.account FROM invoices i JOIN invoice_revisions r ON r.invoice_id=i.id JOIN organizations o ON o.id=r.buyer_id JOIN invoice_sources s ON s.revision_id=r.id JOIN mail_locations l ON l.message_id=s.message_id JOIN local_headers h USING(account,folder,validity,uid) WHERE o.inn=?1 AND i.number=?2 AND h.account IN (SELECT value FROM json_each(?3)) ORDER BY h.date_utc DESC LIMIT 1",params![inn,number,keys_json],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|e|e.to_string())?;
    let Some((payload, account_key)) = row else {
        return Ok(None);
    };
    let login = keys
        .iter()
        .position(|k| k == &account_key)
        .map(|i| accounts[i].login.clone())
        .ok_or("Unknown account")?;
    let header = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
    Ok(Some(UnifiedMailItem {
        account_key,
        login,
        header,
    }))
}

#[tauri::command(async)]
fn crm_link_contact(
    address: String,
    inn: String,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let address = address.trim().to_lowercase();
    let inn = inn.trim();
    if !inn::is_valid_inn(inn) || !address.contains('@') {
        return Err("Проверьте ИНН и email".into());
    }
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    tx.execute("INSERT OR IGNORE INTO organizations(inn) VALUES(?1)", [inn])
        .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO contacts(email) VALUES(?1)",
        [&address],
    )
    .map_err(|e| e.to_string())?;
    tx.execute("INSERT OR IGNORE INTO organization_contacts SELECT o.id,c.id FROM organizations o,contacts c WHERE o.inn=?1 AND c.email=?2",params![inn,address]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod stage3_outgoing_tests {
    use super::*;

    fn draft(html: Option<&str>) -> OutgoingDraft {
        OutgoingDraft {
            attachments: Vec::new(),
            to: vec!["to@example.test".into()],
            cc: Vec::new(),
            bcc: Vec::new(),
            subject: "Тема".into(),
            body: "Привет".into(),
            html: html.map(str::to_owned),
            signature_id: None,
            in_reply_to: None,
            references: None,
        }
    }

    #[test]
    fn append_signature_is_sanitized_and_never_duplicated() {
        let mut d = draft(Some("<p>Привет</p>"));
        append_signature(&mut d, "<b>Alex</b><script>alert(1)</script>", "Alex");
        append_signature(&mut d, "<b>Alex</b><script>alert(1)</script>", "Alex");
        let html = d.html.unwrap();
        assert_eq!(html.matches("data-barabachka-signature=\"true\"").count(), 1);
        assert_eq!(html.matches("<b>Alex</b>").count(), 1);
        assert!(!html.to_lowercase().contains("<script"));
        assert_eq!(d.body.matches("-- \nAlex").count(), 1);
        assert!(d.body.ends_with("-- \nAlex"));

        let mut plain = draft(None);
        append_signature(&mut plain, "<b>Alex</b>", "Alex");
        append_signature(&mut plain, "<b>Alex</b>", "Alex");
        assert!(plain.html.is_none());
        assert_eq!(plain.body.matches("-- \nAlex").count(), 1);

        let mut html_only = draft(Some("<p>Hi</p>"));
        append_signature(&mut html_only, "", "Текстом");
        assert!(html_only.html.unwrap().contains("<p>Hi</p>"));
        assert!(html_only.body.ends_with("-- \nТекстом"));
        assert!(!html_only.body.contains("-- \n-- \n"));

        let mut unchanged = draft(Some("<p>Hi</p>"));
        append_signature(&mut unchanged, "", "");
        assert_eq!(unchanged.html.as_deref(), Some("<p>Hi</p>"));
        assert_eq!(unchanged.body, "Привет");
    }

    #[test]
    fn sent_link_recovery_replaces_stale_epoch_but_never_steals_another_link() {
        let mut db=open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES('a','smtp:test',x'00','accepted'),('b','smtp:test',x'00','accepted')",[]).unwrap();
        {
            let tx=db.transaction().unwrap();
            link_verified_sent(&tx,"a","test","Sent",1,7).unwrap();
            link_verified_sent(&tx,"b","test","Sent",2,9).unwrap();
            tx.commit().unwrap();
        }
        db.execute("INSERT INTO mailbox_epochs(account,folder,validity) VALUES('test','Sent',2)",[]).unwrap();
        {
            let tx=db.transaction().unwrap();
            assert!(link_verified_sent(&tx,"a","test","Sent",1,8).is_err());
            assert!(link_verified_sent(&tx,"a","test","Sent",2,9).is_err());
        }
        {
            let tx=db.transaction().unwrap();
            link_verified_sent(&tx,"a","test","Sent",2,8).unwrap();
            tx.commit().unwrap();
        }
        let link:(u32,u32)=db.query_row("SELECT validity,uid FROM sent_links WHERE operation_id='a'",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(link,(2,8));
        assert_eq!(db.query_row("SELECT uid FROM sent_links WHERE operation_id='b'",[],|r|r.get::<_,u32>(0)).unwrap(),9);
    }

    #[test]
    fn repeated_sent_link_does_not_invalidate_local_message_revision() {
        let mut db=open_cache(std::path::Path::new(":memory:")).unwrap();
        let account="test";
        let payload=serde_json::json!({"account":account,"folder":"Sent","validity":1,"uid":7,"key":"1:7","sender":"test","address":"x@example.test","subject":"fixture","date":"","message_id":"<sent@example.test>","unread":false,"starred":false});
        db.execute("INSERT INTO headers VALUES(?1,'Sent',1,7,?2,100)",params![account,payload.to_string()]).unwrap();
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES('repeat','smtp:test',x'00','accepted')",[]).unwrap();
        let revision=|db:&Connection| -> i64 {
            db.query_row("SELECT revision FROM local_mail WHERE account='test' AND folder='Sent' AND validity=1 AND uid=7",[],|r|r.get(0)).unwrap()
        };
        let before=revision(&db);
        {
            let tx=db.transaction().unwrap();
            link_verified_sent(&tx,"repeat",account,"Sent",1,7).unwrap();
            tx.commit().unwrap();
        }
        let linked=revision(&db);
        assert_eq!(linked,before+1);
        {
            let tx=db.transaction().unwrap();
            link_verified_sent(&tx,"repeat",account,"Sent",1,7).unwrap();
            tx.commit().unwrap();
        }
        assert_eq!(revision(&db),linked);
        assert_eq!(db.query_row("SELECT count(*) FROM sent_links WHERE operation_id='repeat'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    }

    #[test]
    fn uncertain_sent_evidence_never_confirms_or_requeues_smtp() {
        let db=open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,error) VALUES('uncertain-test','smtp:test',x'00','uncertain','SMTP: connection lost')",[]).unwrap();
        record_uncertain_sent_check(&db,"uncertain-test",false).unwrap();
        record_uncertain_sent_check(&db,"uncertain-test",true).unwrap();
        let (status,error):(String,String)=db.query_row("SELECT status,error FROM outgoing_operations WHERE operation_id='uncertain-test'",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(status,"uncertain");
        assert!(error.starts_with("SMTP: connection lost"));
        assert!(error.contains("Совпадающая копия найдена"));
        assert_eq!(error.matches("Проверка IMAP: ").count(),1);
        assert!(!claim_sent_append(&db,"uncertain-test").unwrap());
        assert_eq!(db.query_row("SELECT count(*) FROM sent_links",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn sent_reconciliation_queue_excludes_unconfirmed_and_respects_backoff() {
        let db=open_cache(std::path::Path::new(":memory:")).unwrap();
        for (id,status) in [
            ("queued","queued"), ("sending","sending"), ("uncertain","uncertain"),
            ("accepted","accepted"), ("pending","append_pending"),
            ("synced","synced"), ("deferred","accepted"),
        ] {
            db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,created_at) VALUES(?1,'smtp:test',x'00',?2,unixepoch()-120)",params![id,status]).unwrap();
        }
        db.execute("INSERT INTO outgoing_sync_schedule(operation_id,next_attempt,attempts) VALUES('deferred',unixepoch()+3600,1)",[]).unwrap();
        let mut ids=pending_outgoing_operations_at(&db).unwrap();
        ids.sort();
        assert_eq!(ids,vec!["accepted","pending","synced"]);
        db.execute("INSERT INTO sent_links VALUES('synced','test','Sent',1,7)",[]).unwrap();
        let mut ids=pending_outgoing_operations_at(&db).unwrap();
        ids.sort();
        assert_eq!(ids,vec!["accepted","pending"]);
        db.execute("INSERT INTO mailbox_epochs(account,folder,validity) VALUES('test','Sent',2)",[]).unwrap();
        let mut ids=pending_outgoing_operations_at(&db).unwrap();
        ids.sort();
        assert_eq!(ids,vec!["accepted","pending","synced"]);
    }

    #[test]
    fn dismiss_sent_warnings_preserves_originals_status_and_retry_safety() {
        let db=open_cache(std::path::Path::new(":memory:")).unwrap();
        for (id,status) in [("a","accepted"),("p","append_pending"),("u","uncertain"),("q","queued"),("s","synced")] {
            db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,error) VALUES(?1,'smtp:test',x'0102',?2,'original error')",params![id,status]).unwrap();
        }
        let ids=["a","p","u","q","s","missing"].map(str::to_owned);
        assert_eq!(dismiss_sent_warnings_at(&db,&ids).unwrap(),2);
        assert_eq!(dismiss_sent_warnings_at(&db,&ids).unwrap(),0);
        let preserved:i64=db.query_row("SELECT count(*) FROM outgoing_operations WHERE raw=x'0102' AND error='original error'",[],|r|r.get(0)).unwrap();
        assert_eq!(preserved,5);
        let status:String=db.query_row("SELECT status FROM outgoing_operations WHERE operation_id='p'",[],|r|r.get(0)).unwrap();
        assert_eq!(status,"append_pending");
        assert!(!claim_sent_append(&db,"p").unwrap());
        link_verified_sent(&db,"a","test","Sent",1,7).unwrap();
        let count:i64=db.query_row("SELECT count(*) FROM settings WHERE key LIKE 'sent-warning-dismissed:%'",[],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
    }

    #[test]
    fn sent_mode_defaults_to_auto_but_preserves_explicit_choices() {
        assert_eq!(effective_sent_mode(&serde_json::json!({})), "auto");
        for mode in ["auto","client","server"] {
            assert_eq!(effective_sent_mode(&serde_json::json!({"sent_mode":mode})),mode);
        }
        assert_eq!(effective_sent_mode(&serde_json::json!({"sent_mode":"unknown"})), "server");
    }

    #[test]
    fn sent_auto_requires_two_negative_observations_and_resets_on_location_change() {
        let db=open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES('auto-test','smtp:test',x'00','accepted')",[]).unwrap();
        db.execute("INSERT INTO outgoing_sync_schedule(operation_id,next_attempt,attempts) VALUES('auto-test',10000,7)",[]).unwrap();
        assert!(!auto_sent_append_ready(&db,"auto-test","Sent",1,1000).unwrap());
        let next:i64=db.query_row("SELECT next_attempt FROM outgoing_sync_schedule WHERE operation_id='auto-test'",[],|r|r.get(0)).unwrap();
        assert_eq!(next,1000+SENT_AUTO_GRACE_SECS);
        assert!(!auto_sent_append_ready(&db,"auto-test","Sent",1,1000+SENT_AUTO_GRACE_SECS-1).unwrap());
        assert!(auto_sent_append_ready(&db,"auto-test","Sent",1,1000+SENT_AUTO_GRACE_SECS).unwrap());
        assert!(!auto_sent_append_ready(&db,"auto-test","Sent",2,1300).unwrap());
        assert!(!auto_sent_append_ready(&db,"auto-test","Other Sent",2,1600).unwrap());
        assert!(auto_sent_append_ready(&db,"auto-test","Other Sent",2,1900).unwrap());
        assert!(claim_sent_append(&db,"auto-test").unwrap());
        assert!(!claim_sent_append(&db,"auto-test").unwrap());
        link_verified_sent(&db,"auto-test","test","Other Sent",2,42).unwrap();
        let marker:i64=db.query_row("SELECT count(*) FROM settings WHERE key='sent-auto-missing:auto-test'",[],|r|r.get(0)).unwrap();
        assert_eq!(marker,0);
    }

    #[test]
    fn sent_upgrade_expedites_old_auto_wait_but_not_ambiguous_append() {
        let db=open_cache(std::path::Path::new(":memory:")).unwrap();
        for (id,status,error) in [("wait","accepted",None),("pending","append_pending",None),("failed","accepted",Some("IMAP: connection lost"))] {
            db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,error) VALUES(?1,'smtp:test',x'00',?2,?3)",params![id,status,error]).unwrap();
            db.execute("INSERT INTO settings(key,payload) VALUES(?1,'[]')",[format!("sent-auto-missing:{id}")]).unwrap();
            db.execute("INSERT INTO outgoing_sync_schedule(operation_id,next_attempt,attempts) VALUES(?1,unixepoch()+3600,6)",[id]).unwrap();
        }
        expedite_auto_sent_checks(&db).unwrap();
        let delta=|id:&str|db.query_row("SELECT next_attempt-unixepoch() FROM outgoing_sync_schedule WHERE operation_id=?1",[id],|r|r.get::<_,i64>(0)).unwrap();
        assert!(delta("wait")<=SENT_AUTO_GRACE_SECS);
        assert!(delta("pending")>300);
        assert!(delta("failed")>300);
    }

    #[test]
    fn sent_copy_recovery_claim_only_accepts_smtp_confirmed_message_once() {
        let db=open_cache(std::path::Path::new(":memory:")).unwrap();
        let message=build_outgoing("alex@example.test",draft(Some("<p>Test body</p>"))).unwrap();
        outbox::save(&db,"copy-test","smtp:test",&message,&message.formatted()).unwrap();
        for status in ["queued","sending","uncertain","synced"] {
            db.execute("UPDATE outgoing_operations SET status=?1 WHERE operation_id='copy-test'",[status]).unwrap();
            assert!(!claim_sent_append(&db,"copy-test").unwrap());
        }
        db.execute("UPDATE outgoing_operations SET status='accepted' WHERE operation_id='copy-test'",[]).unwrap();
        assert!(claim_sent_append(&db,"copy-test").unwrap());
        assert!(!claim_sent_append(&db,"copy-test").unwrap());
        let status:String=db.query_row("SELECT status FROM outgoing_operations WHERE operation_id='copy-test'",[],|r|r.get(0)).unwrap();
        assert_eq!(status,"append_pending");
    }

    #[test]
    fn accepted_local_copy_is_visible_without_imap_and_survives_linking() {
        let db=open_cache(std::path::Path::new(":memory:")).unwrap();
        let message=build_outgoing("alex@example.test",draft(Some("<p>Test body</p>"))).unwrap();
        let key=r#"smtp:["imap.example.test",993,"alex@example.test"]"#;
        outbox::save(&db,"send-test",key,&message,&message.formatted()).unwrap();
        assert!(local_sent_messages_at(&db,None).unwrap().is_empty());
        db.execute("UPDATE outgoing_operations SET status='accepted' WHERE operation_id='send-test'",[]).unwrap();
        let copies=local_sent_messages_at(&db,None).unwrap();
        assert_eq!(copies.len(),1);
        assert_eq!(copies[0]["id"],"send-test");
        assert_eq!(copies[0]["status"],"accepted");
        db.execute("UPDATE outgoing_operations SET status='synced' WHERE operation_id='send-test'",[]).unwrap();
        assert_eq!(local_sent_messages_at(&db,None).unwrap()[0]["status"],"synced");
    }

    #[test]
    fn local_sent_attachment_metadata_and_original_survive_imap_link() {
        let mut db=open_cache(std::path::Path::new(":memory:")).unwrap();
        let mut d=draft(Some("<p>Test body</p>"));
        let bytes=vec![0,1,2,255];
        d.attachments.push(OutgoingAttachment{name:"fixture.bin".into(),mime:"application/octet-stream".into(),bytes:bytes.clone()});
        let message=build_outgoing("alex@example.test",d).unwrap();
        let raw=message.formatted();
        let account=r#"["imap.example.test",993,"alex@example.test"]"#;
        outbox::save(&db,"attachment-test",&format!("smtp:{account}"),&message,&raw).unwrap();
        db.execute("UPDATE outgoing_operations SET status='accepted' WHERE operation_id='attachment-test'",[]).unwrap();
        let before=local_sent_messages_at(&db,Some("attachment-test".into())).unwrap();
        assert_eq!(before[0]["hasAttachment"],true);
        assert_eq!(before[0]["attachments"][0]["filename"],"fixture.bin");
        {
            let tx=db.transaction().unwrap();
            link_verified_sent(&tx,"attachment-test",account,"Sent",1,7).unwrap();
            tx.commit().unwrap();
        }
        let after=local_sent_messages_at(&db,Some("attachment-test".into())).unwrap();
        assert_eq!(after[0]["status"],"synced");
        assert_eq!(before[0]["attachments"],after[0]["attachments"]);
        let retained:Vec<u8>=db.query_row("SELECT raw FROM outgoing_operations WHERE operation_id='attachment-test'",[],|r|r.get(0)).unwrap();
        assert_eq!(retained,raw);
        let parsed=mailparse::parse_mail(&retained).unwrap();
        let mut decoded=Vec::new();
        visit_attachment_parts(&parsed,"1",&mut |part,path,filename| {
            decoded.push(decode_attachment(part,path,filename)?);
            Ok(())
        }).unwrap();
        assert_eq!(decoded.len(),1);
        assert_eq!(decoded[0].bytes,bytes);
        let part=after[0]["attachments"][0]["partPath"].as_str().unwrap();
        assert_eq!(local_sent_attachment_at(&db,"attachment-test",part).unwrap().bytes,bytes);
        assert_eq!(after[0]["attachments"][0]["size"],4);
        let linked=list_attachments_at(&mut db,std::path::Path::new(":memory:"),account,"Sent",1,7,false).unwrap();
        assert_eq!(linked.len(),1);
        assert_eq!(linked[0].size,4);
        assert_eq!(linked[0].section.as_deref(),Some(format!("local-sent:{part}").as_str()));
        assert!(linked[0].stored);
        assert!(local_sent_attachment_at(&db,"attachment-test","999").is_err());
        db.execute("UPDATE outgoing_operations SET status='uncertain' WHERE operation_id='attachment-test'",[]).unwrap();
        assert!(local_sent_attachment_at(&db,"attachment-test",part).is_err());
    }

    #[test]
    fn outgoing_builds_alternative_and_mixed_messages() {
        let mut d = draft(Some("<p>Привет<script>alert(1)</script></p>"));
        d.in_reply_to = Some("<root@example.test>".into());
        d.references = Some("<root@example.test> <parent@example.test>".into());
        let message = build_outgoing("Alex <alex@example.test>", d).unwrap();
        let raw = String::from_utf8_lossy(&message.formatted()).to_string();
        let low = raw.to_lowercase();
        assert!(low.contains("multipart/alternative"));
        assert!(low.contains("text/plain"));
        assert!(low.contains("text/html"));
        assert!(!low.contains("<script"));
        assert!(low.contains("in-reply-to:"));
        assert!(low.contains("references:"));

        let mut d = draft(Some("<p>Привет</p>"));
        d.attachments = vec![OutgoingAttachment {
            name: "doc.txt".into(),
            mime: "text/plain".into(),
            bytes: b"hello".to_vec(),
        }];
        let message = build_outgoing("alex@example.test", d).unwrap();
        let raw = String::from_utf8_lossy(&message.formatted()).to_string();
        let low = raw.to_lowercase();
        assert!(low.contains("multipart/mixed"));
        assert!(low.contains("multipart/alternative"));
        assert!(low.contains("doc.txt"));
        assert!(low.contains("content-disposition: attachment"));

        let message = build_outgoing("alex@example.test", draft(None)).unwrap();
        let raw = String::from_utf8_lossy(&message.formatted()).to_string();
        assert!(!raw.to_lowercase().contains("multipart/"));
        assert!(raw.to_lowercase().contains("text/plain"));

        let mut big = draft(None);
        big.attachments = vec![OutgoingAttachment {
            name: "big.bin".into(),
            mime: "application/octet-stream".into(),
            bytes: vec![0; 16 * 1024 * 1024 + 1],
        }];
        assert!(build_outgoing("alex@example.test", big).is_err());
        let mut bad = draft(None);
        bad.attachments = vec![OutgoingAttachment {
            name: "../evil".into(),
            mime: "text/plain".into(),
            bytes: vec![1],
        }];
        assert!(build_outgoing("alex@example.test", bad).is_err());
        let mut no_to = draft(None);
        no_to.to.clear();
        assert!(build_outgoing("alex@example.test", no_to).is_err());
        let mut header_injection = draft(None);
        header_injection.in_reply_to = Some("<a>\r\nBcc: evil@example.test".into());
        assert!(build_outgoing("alex@example.test", header_injection).is_err());
    }
}

#[cfg(test)]
mod hydration_tests {
    use super::*;

    fn temp_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "barabachka-{label}-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn hydrate_mail_reads_body_segments_and_metadata_locally() {
        let path = temp_path("hydrate");
        let account = serde_json::json!(["imap.example.test", 993, "user@example.test"]).to_string();
        save_body(
            &path,
            &account,
            "INBOX",
            1,
            42,
            &MailBody {
                text: "Ответ клиенту\n\nС уважением,\nИван\n\n> Старое письмо".into(),
                html: Some("<p>Ответ клиенту</p>".into()),
            },
        )
        .unwrap();
        {
            let db = open_cache(&path).unwrap();
            db.execute(
                "INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,disposition,transfer_encoding,charset,encoded_size,is_attachment) VALUES(?1,'INBOX',1,42,'2','application/pdf','invoice.pdf','attachment','base64',NULL,1234,1)",
                params![account],
            )
            .unwrap();
            db.execute(
                "DELETE FROM mail_body_segments WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=42",
                params![account],
            )
            .unwrap();
        }
        let first = hydrate_mail_at(&path, &account, "INBOX", 1, 42).unwrap();
        assert!(first.body_cached);
        assert!(first.text.starts_with("Ответ клиенту"));
        assert_eq!(first.html.as_deref(), Some("<p>Ответ клиенту</p>"));
        assert!(first.segments.iter().any(|s| s.kind == "body"));
        assert!(first.segments.iter().any(|s| s.kind == "quote"));
        assert_eq!(first.attachments.len(), 1);
        assert_eq!(first.attachments[0].filename, "invoice.pdf");
        assert!(!first.attachment_error);
        let second = hydrate_mail_at(&path, &account, "INBOX", 1, 42).unwrap();
        assert_eq!(second.segments.len(), first.segments.len());
        let db = open_cache(&path).unwrap();
        let stored: i64 = db
            .query_row(
                "SELECT count(*) FROM mail_body_segments WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=42 AND parser_version IN (3,4)",
                params![account],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, 0, "hydration must not write segments");
        drop(db);
        let _ = std::fs::remove_file(&path);
    }


    #[test]
    fn hydration_does_not_decode_retained_attachments_before_displaying_text() {
        let path=temp_path("hydrate-no-mime");
        let account="owner@example.test";
        let raw=b"From: client@example.test\r\nTo: owner@example.test\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=example\r\n\r\n--example\r\nContent-Type: text/plain\r\n\r\nRequest\r\n--example\r\nContent-Type: application/msword\r\nContent-Disposition: attachment; filename=card.doc\r\n\r\nabc\r\n--example--\r\n";
        save_raw(&path,account,"INBOX",1,7,raw).unwrap();
        save_body(&path,account,"INBOX",1,7,&MailBody{text:"Request".into(),html:None}).unwrap();
        let mut db=open_cache(&path).unwrap();
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)",[serde_json::json!([{"account":account,"folder":"INBOX","mode":"process"}]).to_string()]).unwrap();
        db.execute("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,disposition,encoded_size,is_attachment) VALUES(?1,'INBOX',1,7,'2','application/msword','card.doc','attachment',3,1)",[account]).unwrap();
        let result=hydrate_mail_at(&path,account,"INBOX",1,7).unwrap();
        assert_eq!(result.text,"Request");
        assert_eq!(result.attachments.len(),1);
        assert!(!result.attachments[0].stored);
        assert_eq!(db.query_row("SELECT count(*) FROM attachments",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        let id:String=db.query_row("SELECT id FROM mail_messages WHERE account=?1",[account],|r|r.get(0)).unwrap();
        process_mime(&mut db,&id).unwrap();
        let result=hydrate_mail_at(&path,account,"INBOX",1,7).unwrap();
        assert!(result.attachments[0].stored);
        drop(db);
        let _=std::fs::remove_file(&path);
    }


    #[test]
    fn inline_image_index_preserves_files_and_repairs_legacy_metadata() {
        let path=temp_path("mime-display-index");
        let account="local-test";
        let raw=b"MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: image/png; name=logo.png\r\nContent-Disposition: inline; filename=logo.png\r\nContent-ID: <logo>\r\nContent-Transfer-Encoding: base64\r\n\r\nYWJj\r\n--x\r\nContent-Type: image/png; name=photo.png\r\nContent-Disposition: attachment; filename=photo.png\r\nContent-Transfer-Encoding: base64\r\n\r\nZGVm\r\n--x--\r\n";
        save_raw(&path,account,"INBOX",1,7,raw).unwrap();
        let mut db=open_cache(&path).unwrap();
        let id:String=db.query_row("SELECT id FROM mail_messages",[],|r|r.get(0)).unwrap();
        process_mime(&mut db,&id).unwrap();
        process_mime(&mut db,&id).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM attachments",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert_eq!(db.query_row("SELECT coalesce(b.content,a.content) FROM attachments a LEFT JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.filename='photo.png'",[],|r|r.get::<_,Vec<u8>>(0)).unwrap(),b"def");
        let metadata=|db:&Connection|db.query_row("SELECT inline_image_paths FROM mail_mime_display_index WHERE message_id=?1",[&id],|r|r.get::<_,String>(0)).unwrap();
        assert_eq!(serde_json::from_str::<HashSet<String>>(&metadata(&db)).unwrap(),HashSet::from(["1.1".to_string()]));
        let first=hydrate_mail_at(&path,account,"INBOX",1,7).unwrap();
        assert_eq!(first.attachments.len(),1);
        assert_eq!(first.attachments[0].filename,"photo.png");
        // Simulate an existing archive before this additive migration.
        db.execute_batch("DROP TABLE mail_mime_display_index; DELETE FROM settings WHERE key='mail-mime-display-index-v1';").unwrap();
        drop(db);
        let mut db=open_cache(&path).unwrap();
        let old=hydrate_mail_at(&path,account,"INBOX",1,7).unwrap();
        assert_eq!(old.attachments.len(),1);
        assert_eq!(old.attachments[0].filename,"photo.png");
        assert_eq!(db.query_row("SELECT count(*) FROM mail_mime_display_index",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        let repaired=list_attachments_at(&mut db,&path,account,"INBOX",1,7,true).unwrap();
        assert_eq!(repaired.len(),1);
        assert_eq!(repaired[0].filename,"photo.png");
        assert_eq!(serde_json::from_str::<HashSet<String>>(&metadata(&db)).unwrap(),HashSet::from(["1.1".to_string()]));
        assert_eq!(db.query_row("SELECT attempts FROM processing_jobs WHERE kind='mime'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        drop(db);
        let _=std::fs::remove_file(&path);
    }

    #[test]
    fn analysis_backoff_only_grows_on_empty_passes_and_is_bounded() {
        let mut delay=10;
        for expected in [20,40,60,60] {
            delay=next_analysis_delay(delay,false);
            assert_eq!(delay,expected);
        }
        assert_eq!(next_analysis_delay(delay,true),10);
        assert_eq!(next_analysis_delay(10,true),10);
    }

    #[test]
    fn unchanged_body_does_not_requeue_crm_or_write_during_active_writer() {
        let path=temp_path("body-noop");
        let account="local-test";
        let db=open_cache(&path).unwrap();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',1,7,'{}',0)",[account]).unwrap();
        let body=MailBody{text:"uniqueoldword".into(),html:None};
        save_body(&path,account,"INBOX",1,7,&body).unwrap();
        db.execute("UPDATE crm_header_queue SET status='done',fingerprint='already-checked'",[]).unwrap();
        // An unchanged save needs no SQLite writer lock.
        db.execute_batch("BEGIN IMMEDIATE;").unwrap();
        save_body(&path,account,"INBOX",1,7,&body).unwrap();
        db.execute_batch("ROLLBACK;").unwrap();
        let status=||db.query_row("SELECT status FROM crm_header_queue",[],|r|r.get::<_,String>(0)).unwrap();
        assert_eq!(status(),"done");
        // Missing segments are repaired without requeuing an unchanged body.
        db.execute("DELETE FROM mail_body_segments",[]).unwrap();
        save_body(&path,account,"INBOX",1,7,&body).unwrap();
        assert_eq!(status(),"done");
        assert!(cached_segments(&db,account,"INBOX",1,7,&body.text).unwrap().is_some());
        // Genuine content changes must still update search and CRM.
        save_body(&path,account,"INBOX",1,7,&MailBody{text:"uniquenewword".into(),html:None}).unwrap();
        assert_eq!(status(),"pending");
        let hits=|term:&str|db.query_row("SELECT count(*) FROM mail_search WHERE mail_search MATCH ?1",[term],|r|r.get::<_,i64>(0)).unwrap();
        assert_eq!(hits("uniqueoldword"),0);
        assert_eq!(hits("uniquenewword"),1);
        drop(db);
        let _=std::fs::remove_file(&path);
    }

    #[test]
    fn archive_batch_selects_newest_and_prioritizes_live_arrivals() {
        let mut pending:Vec<u32>=(1..=20_000).rev().collect();
        select_archive_batch(&mut pending,&HashSet::new());
        assert_eq!(pending,vec![20_000,19_999,19_998]);
        let mut pending:Vec<u32>=(1..=20_000).collect();
        let recent=HashSet::from([5,12,16,19,23,30,35,42,45]);
        select_archive_batch(&mut pending,&recent);
        assert_eq!(pending,vec![45,42,35,30,23,19,16,12]);
        let mut pending=vec![5,7];
        select_archive_batch(&mut pending,&HashSet::new());
        assert_eq!(pending,vec![7,5]);
    }

    #[test]
    fn archive_resume_skips_indexed_text_but_not_incomplete_or_other_epoch() {
        let path=temp_path("archive-resume");
        let account="local-test";
        let db=open_cache(&path).unwrap();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',1,7,?2,0)",params![account,r#"{"thread_metadata_version":3}"#]).unwrap();
        db.execute("INSERT INTO remote_message_structure(account,folder,validity,uid,structure) VALUES(?1,'INBOX',1,7,'indexed-v1')",[account]).unwrap();
        assert!(!archive_text_ready(&path,account,"INBOX",1,7).unwrap());
        save_body(&path,account,"INBOX",1,7,&MailBody{text:"Already cached".into(),html:None}).unwrap();
        assert!(archive_text_ready(&path,account,"INBOX",1,7).unwrap());
        assert!(!has_raw(&path,account,"INBOX",1,7).unwrap());
        assert!(!archive_text_ready(&path,account,"INBOX",2,7).unwrap());
        db.execute("UPDATE headers SET payload=json_set(payload,'$.thread_metadata_version',0) WHERE account=?1",[account]).unwrap();
        assert!(!archive_text_ready(&path,account,"INBOX",1,7).unwrap());
        drop(db);
        let _=std::fs::remove_file(&path);
    }

    #[test]
    fn cached_mail_opens_while_background_writer_holds_transaction() {
        let path=temp_path("hydrate-active-writer");
        let account="local-test";
        save_body(&path,account,"INBOX",1,7,&MailBody{text:"Already cached".into(),html:None}).unwrap();
        let writer=open_cache(&path).unwrap();
        writer.execute("DELETE FROM mail_body_segments",[]).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE;").unwrap();
        writer.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('test-active-writer','1')",[]).unwrap();
        let mail=hydrate_mail_at(&path,account,"INBOX",1,7).unwrap();
        assert!(mail.body_cached);
        assert_eq!(mail.text,"Already cached");
        assert!(!mail.segments.is_empty());
        writer.execute_batch("ROLLBACK;").unwrap();
        drop(writer);
        let _=std::fs::remove_file(&path);
    }

    #[test]
    fn hydrate_mail_returns_partial_metadata_without_cached_body() {
        let path = temp_path("hydrate-partial");
        let account = serde_json::json!(["imap.example.test", 993, "user@example.test"]).to_string();
        open_cache(&path).unwrap();
        {
            let db = open_cache(&path).unwrap();
            db.execute(
                "INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,disposition,transfer_encoding,charset,encoded_size,is_attachment) VALUES(?1,'INBOX',1,7,'2','application/pdf','remote.pdf','attachment','base64',NULL,77,1)",
                params![account],
            )
            .unwrap();
        }
        let result = hydrate_mail_at(&path, &account, "INBOX", 1, 7).unwrap();
        assert!(!result.body_cached);
        assert!(result.text.is_empty());
        assert!(result.html.is_none());
        assert!(result.segments.is_empty());
        assert_eq!(result.attachments.len(), 1);
        assert_eq!(result.attachments[0].filename, "remote.pdf");
        assert!(!result.attachments[0].stored);
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod search_index_tests {
    use super::*;

    fn temp_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "barabachka-{label}-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn matches(db: &Connection, term: &str) -> i64 {
        db.query_row(
            "SELECT count(*) FROM mail_search WHERE mail_search MATCH ?1",
            [term],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn rowid_search_triggers_track_header_and_body_lifecycle() {
        let path = temp_path("search-rowid");
        let db = open_cache(&path).unwrap();
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{\"subject\":\"alpha\"}',0)",
            [],
        )
        .unwrap();
        assert_eq!(matches(&db, "alpha"), 1);
        db.execute(
            "INSERT INTO bodies(account,folder,validity,uid,payload) VALUES('a','INBOX',1,1,'{\"text\":\"beta body\"}')",
            [],
        )
        .unwrap();
        assert_eq!(matches(&db, "alpha"), 1);
        assert_eq!(matches(&db, "beta"), 1);
        db.execute(
            "UPDATE bodies SET payload='{\"text\":\"gamma body\"}' WHERE account='a' AND folder='INBOX' AND validity=1 AND uid=1",
            [],
        )
        .unwrap();
        assert_eq!(matches(&db, "beta"), 0);
        assert_eq!(matches(&db, "gamma"), 1);
        assert_eq!(matches(&db, "alpha"), 1);
        db.execute(
            "DELETE FROM bodies WHERE account='a' AND folder='INBOX' AND validity=1 AND uid=1",
            [],
        )
        .unwrap();
        assert_eq!(matches(&db, "gamma"), 0);
        assert_eq!(matches(&db, "alpha"), 1);
        db.execute(
            "INSERT INTO bodies(account,folder,validity,uid,payload) VALUES('a','INBOX',1,1,'{\"text\":\"delta body\"}')",
            [],
        )
        .unwrap();
        db.execute(
            "DELETE FROM headers WHERE account='a' AND folder='INBOX' AND validity=1 AND uid=1",
            [],
        )
        .unwrap();
        assert_eq!(matches(&db, "delta"), 0);
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_search", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_search_ids", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{\"subject\":\"omega\"}',0)",
            [],
        )
        .unwrap();
        assert_eq!(matches(&db, "omega"), 1);
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_search", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn migration_19_to_20_preserves_populated_legacy_crm_data() {
        let path = temp_path("crm-migrate");
        {
            let db = open_cache(&path).unwrap();
            db.execute("INSERT INTO organizations(id,inn,name,ogrn,address) VALUES(1,'7707083893','ООО Ромашка','1027700132195','Москва, ул. Тестовая, 1')", []).unwrap();
            db.execute("INSERT INTO contacts(id,email,name,phone) VALUES(1,'Client@Example.ru','Иван','+7 (495) 111-22-33')", []).unwrap();
            db.execute("INSERT INTO organization_contacts(organization_id,contact_id) VALUES(1,1)", []).unwrap();
            db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1','a',x'01')", []).unwrap();
            db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(1,'m1')", []).unwrap();
            let payload = serde_json::json!({"account":"a","folder":"INBOX","validity":1,"uid":1,"key":"1:1","sender":"Иван","address":"client@example.ru","subject":"Test","date":"","message_id":"<m1@example.test>","unread":false,"starred":false,"folder":"INBOX","uid":1,"validity":1}).to_string();
            db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,?1,100)", [payload]).unwrap();
            db.execute_batch(
                "PRAGMA foreign_keys=OFF;
                 PRAGMA legacy_alter_table=ON;
                 DROP TRIGGER IF EXISTS crm_organizations_defaults;
                 DROP TRIGGER IF EXISTS crm_contacts_defaults;
                 DROP TRIGGER IF EXISTS crm_contact_email_insert;
                 DROP TRIGGER IF EXISTS crm_contact_email_update;
                 DROP TRIGGER IF EXISTS crm_mail_message_insert;
                 DROP TRIGGER IF EXISTS crm_mail_message_raw_update;
                 DROP TRIGGER IF EXISTS crm_local_mail_insert;
                 DROP TRIGGER IF EXISTS crm_headers_crm_update;
                 DROP TABLE IF EXISTS crm_managers;
                 DROP TABLE IF EXISTS crm_organization_branches;
                 DROP VIEW IF EXISTS crm_verified_contact_links;
                 DROP VIEW IF EXISTS crm_verified_mail_links;
                 DROP VIEW IF EXISTS crm_verified_message_links;
                 DROP TABLE IF EXISTS crm_mail_org_quarantine;
                 DROP TABLE IF EXISTS crm_message_org_quarantine;
                 DROP TABLE IF EXISTS crm_contact_org_quarantine;
                 DROP TABLE IF EXISTS crm_legacy_link_clusters;
                 DROP VIEW IF EXISTS crm_suspect_organizations;
                 DROP TABLE IF EXISTS crm_contact_org_exclusions;
                 DROP TABLE IF EXISTS crm_organization_phones;
                 DROP TABLE IF EXISTS crm_organization_emails;
                 DROP TABLE IF EXISTS crm_organization_domains;
                 DROP TABLE IF EXISTS crm_contact_emails;
                 DROP TABLE IF EXISTS crm_contact_phones;
                 DROP TABLE IF EXISTS crm_notes;
                 DROP TABLE IF EXISTS crm_review_items;
                 DROP TABLE IF EXISTS crm_merge_log;
                 DROP TABLE IF EXISTS crm_extract_proposals;
                 DROP TABLE IF EXISTS crm_extraction_queue;
                 DROP TABLE IF EXISTS crm_header_queue;
                 DROP TABLE IF EXISTS crm_local_organizations;
                 DROP TABLE IF EXISTS crm_dadata_cache;
                 DROP TABLE IF EXISTS crm_field_sources;
                 DROP TABLE IF EXISTS crm_assignment_rules;
                 DROP TABLE IF EXISTS crm_assignment_exclusions;
                 DROP TABLE IF EXISTS crm_assignment_state;
                 DROP TABLE IF EXISTS crm_assignment_pending;
                 DROP INDEX IF EXISTS organizations_archived_idx;
                 DROP INDEX IF EXISTS organizations_region_idx;
                 DROP INDEX IF EXISTS organizations_city_idx;
                 DROP INDEX IF EXISTS organizations_manager_idx;
                 DROP INDEX IF EXISTS organizations_name_idx;
                 DROP INDEX IF EXISTS contacts_email_norm_idx;
                 DROP INDEX IF EXISTS contacts_phone_norm_idx;
                 DROP INDEX IF EXISTS contacts_name_idx;
                 DROP INDEX IF EXISTS contacts_archived_idx;
                 DROP INDEX IF EXISTS organization_identification_inn;
                 ALTER TABLE organizations RENAME TO organizations_crm_old;
                 CREATE TABLE organizations (id INTEGER PRIMARY KEY, inn TEXT NOT NULL UNIQUE CHECK(length(inn) IN (10,12) AND inn NOT GLOB '*[^0-9]*'), name TEXT, ogrn TEXT, address TEXT);
                 INSERT INTO organizations(id,inn,name,ogrn,address) SELECT id,inn,name,ogrn,address FROM organizations_crm_old;
                 DROP TABLE organizations_crm_old;
                 ALTER TABLE contacts RENAME TO contacts_crm_old;
                 CREATE TABLE contacts (id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, name TEXT, phone TEXT);
                 INSERT INTO contacts(id,email,name,phone) SELECT id,email,name,phone FROM contacts_crm_old;
                 DROP TABLE contacts_crm_old;
                 DELETE FROM storage_migrations WHERE version=20;
                 PRAGMA user_version=19;
                 PRAGMA legacy_alter_table=OFF;
                 PRAGMA foreign_keys=ON;",
            )
            .unwrap();
        }
        let db = open_cache(&path).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), commercial_memory::SCHEMA_VERSION);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=20", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=21", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=22", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=23", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=24", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=25", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=26", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=27", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let (name, legal, source, created): (Option<String>, Option<String>, String, i64) = db.query_row("SELECT name,legal_address,source,created_at FROM organizations WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        assert_eq!(name.as_deref(), Some("ООО Ромашка"));
        assert_eq!(legal.as_deref(), Some("Москва, ул. Тестовая, 1"));
        assert_eq!(source, "legacy");
        assert!(created > 0);
        assert_eq!(db.query_row("SELECT count(*) FROM organization_contacts WHERE organization_id=1 AND contact_id=1", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM organization_messages WHERE organization_id=1 AND message_id='m1'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let (email_norm, phone_norm): (String, Option<String>) = db.query_row("SELECT (SELECT normalized FROM crm_contact_emails WHERE contact_id=1), (SELECT normalized FROM crm_contact_phones WHERE contact_id=1)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(email_norm, "client@example.ru");
        assert_eq!(phone_norm.as_deref(), Some("74951112233"));
        assert_eq!(db.query_row("SELECT phone_normalized FROM contacts WHERE id=1", [], |r| r.get::<_, Option<String>>(0)).unwrap().as_deref(), Some("74951112233"));
        assert_eq!(db.query_row("SELECT count(*) FROM crm_extraction_queue WHERE message_id='m1' AND status='pending'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM crm_header_queue q JOIN local_mail l ON l.id=q.local_id WHERE l.account='a' AND l.uid=1 AND q.status='pending'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn migration_18_to_19_rebuilds_search_rowid_tracking() {
        let path = temp_path("search-migrate");
        {
            let db = open_cache(&path).unwrap();
            db.execute(
                "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{\"subject\":\"legacy subject\"}',0)",
                [],
            )
            .unwrap();
            db.execute_batch(
                "DROP TABLE mail_search_ids;
                 DROP TRIGGER search_headers_insert;
                 DROP TRIGGER search_headers_update;
                 DROP TRIGGER search_headers_delete;
                 DROP TRIGGER search_bodies_insert;
                 DROP TRIGGER search_bodies_update;
                 DROP TRIGGER search_bodies_delete;
                 DELETE FROM storage_migrations WHERE version=19;
                 PRAGMA user_version=18;",
            )
            .unwrap();
        }
        let db = open_cache(&path).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            commercial_memory::SCHEMA_VERSION
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_search_ids", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        db.execute(
            "UPDATE headers SET payload=json_set(payload,'$.subject','updated subject') WHERE account='a' AND folder='INBOX' AND validity=1 AND uid=1",
            [],
        )
        .unwrap();
        assert_eq!(matches(&db, "legacy"), 0);
        assert_eq!(matches(&db, "updated"), 1);
        drop(db);
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod storage_diagnostic_tests {
    use super::*;

    fn temp_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "barabachka-{label}-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn payment_tables_have_separate_storage_category() {
        for table in ["customer_payments","payment_import_batches","payment_manual_links","payment_link_history","payment_correction_history"] {
            assert_eq!(storage_category_id(table),"payments");
        }
        assert!(STORAGE_CATEGORIES.iter().any(|(id,_)|*id=="payments"));
    }

    #[test]
    fn storage_usage_separates_physical_logical_and_handles_dbstat_absence() {
        let path = temp_path("usage");
        {
            let db = open_cache(&path).unwrap();
            db.execute(
                "INSERT INTO settings VALUES('theme',?1)",
                ["a".repeat(4096)],
            )
            .unwrap();
            db.execute_batch(
                "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{\"subject\":\"hello\"}',0);
                 INSERT INTO bodies(account,folder,validity,uid,payload) VALUES('a','INBOX',1,1,'{\"text\":\"hello body\"}');",
            )
            .unwrap();
        }
        let usage = storage_usage_at(&path).unwrap();
        assert!(usage.database_bytes > 0);
        assert!(usage.page_size > 0);
        assert!(usage.page_count > 0);
        assert_eq!(
            usage.physical_total_bytes,
            usage.page_size * usage.page_count
        );
        assert_eq!(usage.reusable_bytes, usage.page_size * usage.free_pages);
        assert!(!usage.reclaim_enabled);
        assert!(!usage.reclaim_reason.is_empty());
        assert_eq!(usage.reclaimable_messages, 0);
        assert_eq!(usage.reclaimable_bytes, 0);
        assert!(usage.logical.headers_bytes > 0);
        assert!(usage.logical.bodies_bytes > 0);
        assert!(usage.logical.total_bytes >= usage.logical.headers_bytes + usage.logical.bodies_bytes);
        if usage.dbstat_available {
            assert_eq!(
                usage.categories.iter().map(|c| c.bytes).sum::<u64>(),
                usage.physical_total_bytes
            );
            assert!(usage.categories.iter().any(|c| c.id == "service" && c.bytes > 0));
            assert!(usage.categories.iter().any(|c| c.id == "free"));
            assert!(usage.dbstat_message.is_none());
        } else {
            assert!(usage.categories.is_empty());
            assert!(usage.dbstat_message.is_some());
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn storage_diagnostics_reports_integrity_and_inconsistent_rows() {
        let path = temp_path("diagnostics");
        drop(open_cache(&path).unwrap());
        {
            let raw = Connection::open(&path).unwrap();
            crate::mail_identity::register_hash_function(&raw).unwrap();
            raw.execute_batch(
                "PRAGMA foreign_keys=OFF;
                 INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{\"subject\":\"one\"}',0);
                 INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES('a','INBOX',1,2,'INBOX',0,0);
                 INSERT INTO mail_messages(id,account,raw) VALUES('m1','a',x'0102');
                 INSERT INTO raw_messages(account,folder,validity,uid,raw) VALUES('a','INBOX',1,9,x'0102');
                 INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES('a','INBOX',1,9,'m1');
                 INSERT INTO pending_mail_moves(account,source_folder,source_validity,source_uid,target_folder,message_id,moved_at) VALUES('a','INBOX',1,3,'Archive','missing',0);
                 INSERT INTO outgoing_operations(operation_id,account_key,raw,status,created_at) VALUES('op1','a',x'00','mystery-status',0);",
            )
            .unwrap();
        }
        let report = storage_diagnostics_at(&path).unwrap();
        assert!(report.quick_check_ok, "{:?}", report.quick_check);
        let issue = |id: &str| {
            report
                .composite_key_issues
                .iter()
                .find(|i| i.id == id)
                .map(|i| i.count)
                .unwrap_or(0)
        };
        assert!(issue("headers_missing_body") >= 1);
        assert!(issue("local_mail_missing_header") >= 1);
        assert!(issue("pending_moves_missing_message") >= 1);
        assert!(report.duplicate_originals >= 1);
        assert!(report.foreign_key_violations >= 1);
        assert!(report.drafts_outbox.unknown_operations >= 1);
        assert!(report.originals.mail_locations >= 1);
        assert_eq!(report.moves.pending_mail_moves, 1);
        assert!(report.counts.iter().any(|c| c.table == "headers" && c.rows == 1));
        let _ = std::fs::remove_file(&path);
    }
}
