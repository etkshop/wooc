mod document_extraction;
mod docx_extraction;
mod identification;
mod inn;
mod invoice_parser;
mod mail_sync;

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
}
#[tauri::command(async)]
fn local_sent_messages(app_handle: tauri::AppHandle) -> Result<Vec<serde_json::Value>, String> {
    use mailparse::MailHeaderMap;
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT operation_id,account_key,created_at,status,raw FROM outgoing_operations WHERE status IN ('sending','uncertain','accepted','append_pending','synced') ORDER BY created_at DESC LIMIT 500").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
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
        let body = if mail.subparts.is_empty() {
            mail.get_body().unwrap_or_default()
        } else {
            mail.subparts
                .iter()
                .find(|p| p.ctype.mimetype == "text/plain")
                .and_then(|p| p.get_body().ok())
                .unwrap_or_default()
        };
        let message_id = header("Message-ID");
        if message_id.is_empty() {
            continue;
        }
        let account = key.strip_prefix("smtp:").unwrap_or("");
        let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM headers WHERE account=?1 AND json_extract(payload,'$.message_id')=?2)",params![account,message_id],|r|r.get(0)).map_err(|e|e.to_string())?;
        if exists && status == "synced" {
            continue;
        }
        result.push(serde_json::json!({"id":id,"login":login,"date":date,"status":status,"messageId":message_id,"inReplyTo":header("In-Reply-To"),"references":header("References"),"subject":header("Subject"),"recipient":header("To"),"body":body}));
    }
    Ok(result)
}

#[tauri::command(async)]
fn list_outgoing_operations(
    app_handle: tauri::AppHandle,
) -> Result<Vec<OutgoingOperationSummary>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT operation_id,account_key,status,created_at,error,raw FROM outgoing_operations ORDER BY created_at DESC,operation_id LIMIT 500").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Vec<u8>>(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        use mailparse::MailHeaderMap;
        let (operation_id, account_key, status, created_at, error, raw) =
            row.map_err(|e| e.to_string())?;
        let parsed = mailparse::parse_mail(&raw).ok();
        let subject = parsed
            .as_ref()
            .and_then(|m| m.headers.get_first_value("Subject"))
            .unwrap_or_default();
        let recipient = parsed
            .as_ref()
            .and_then(|m| m.headers.get_first_value("To"))
            .unwrap_or_default();
        result.push(OutgoingOperationSummary {
            operation_id,
            account_key,
            status,
            created_at,
            error,
            subject,
            recipient,
        });
    }
    Ok(result)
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
    let db = open_cache(&cache_path(app)?)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS outgoing_operations(operation_id TEXT PRIMARY KEY, account_key TEXT NOT NULL, raw BLOB NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()), error TEXT); CREATE TABLE IF NOT EXISTS outgoing_sync_schedule(operation_id TEXT PRIMARY KEY, next_attempt INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0);").map_err(|e|e.to_string())?;
    let mut stmt=db.prepare("SELECT o.operation_id FROM outgoing_operations o LEFT JOIN outgoing_sync_schedule s USING(operation_id) WHERE o.status IN ('accepted','uncertain','append_pending','sending') AND (o.status='accepted' OR o.created_at < unixepoch()-60) AND coalesce(s.next_attempt,0)<=unixepoch() ORDER BY coalesce(s.next_attempt,0),o.created_at LIMIT 10").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}
fn schedule_outgoing_retry(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    let db = open_cache(&cache_path(app)?)?;
    db.execute("INSERT INTO outgoing_sync_schedule(operation_id,next_attempt,attempts) VALUES(?1,unixepoch()+60,1) ON CONFLICT(operation_id) DO UPDATE SET attempts=attempts+1,next_attempt=unixepoch()+min(3600,60*(1 << min(attempts,6)))",params![id]).map_err(|e|e.to_string())?;
    Ok(())
}
async fn outgoing_sync_worker(app: tauri::AppHandle) {
    loop {
        match pending_outgoing_operations(&app) {
            Ok(ids) => {
                for id in ids {
                    if let Err(e) = schedule_outgoing_retry(&app, &id) {
                        log::warn!("Outgoing scheduling: {}", e);
                        continue;
                    }
                    if let Err(e) = reconcile_sent_message(id, app.clone()).await {
                        log::warn!("Outgoing reconciliation: {}", e);
                    }
                }
            }
            Err(e) => log::warn!("Outgoing queue: {}", e),
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

#[tauri::command]
async fn reconcile_sent_message(
    operation_id: String,
    app_handle: tauri::AppHandle,
) -> Result<String, String> {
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
    if status == "synced" {
        return Ok(status);
    }
    if !matches!(
        status.as_str(),
        "accepted" | "uncertain" | "sending" | "append_pending"
    ) {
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
            config
                .get("sent_mode")
                .and_then(|v| v.as_str())
                .unwrap_or("server")
                .to_owned(),
        )
    };
    let found=tokio::time::timeout(Duration::from_secs(60),async {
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
                if sent_folder.as_deref().map_or_else(||attrs.iter().any(|a|a.trim_start_matches('\\')=="sent"),|folder|folder==name.name()){sent.push(name.name().to_string());}
                if matches!(name.name().to_lowercase().as_str(),"sent"|"sent items"|"sent messages"|"inbox.sent"|"inbox/sent"){fallback_sent.push(name.name().to_string());}
            }
        }
        if sent.is_empty() && sent_folder.is_none() && fallback_sent.len()==1 {sent=fallback_sent;}
        if sent.len()!=1{let _=session.logout().await;return Err("Unique IMAP Sent folder not found".to_string());}
        session.select(&sent[0]).await.map_err(|e|e.to_string())?;
        let ids=session.uid_search(format!("HEADER Message-ID \"{}\"",message_id)).await.map_err(|e|e.to_string())?;
        let mut exact=false;
        for uid in ids {
            let mut headers=session.uid_fetch(uid.to_string(),"(BODY.PEEK[HEADER])").await.map_err(|e|e.to_string())?;
            while let Some(item)=headers.try_next().await.map_err(|e|e.to_string())?{
                if let Some(raw)=item.header(){
                    let (fields,_)=mailparse::parse_headers(raw).map_err(|e|e.to_string())?;
                    if fields.get_first_value("Message-ID").is_some_and(|id|id.trim()==message_id.trim()){exact=true;}
                }
            }
            if exact{break;}
        }
        if !exact && status=="accepted" && matches!(save_mode.as_str(),"client"|"server") {
            let claimed={
                let db=open_cache(&path)?;
                db.execute("UPDATE outgoing_operations SET status='append_pending' WHERE operation_id=?1 AND status='accepted'",params![operation_id]).map_err(|e|e.to_string())?==1
            };
            if claimed {
                if let Err(e)=session.append(&sent[0],Some("(\\Seen)"),None,&raw).await {
                    let db=open_cache(&path)?;
                    db.execute("UPDATE outgoing_operations SET error=?2 WHERE operation_id=?1",params![operation_id,e.to_string()]).map_err(|e|e.to_string())?;
                    return Err(e.to_string());
                }
                let _=session.logout().await;
                return Ok::<bool,String>(true);
            }
        }
        let _=session.logout().await;
        Ok::<bool,String>(exact)
    }).await.map_err(|_|"IMAP reconciliation timed out".to_string())??;
    if found {
        let db = open_cache(&path)?;
        db.execute(
            "UPDATE outgoing_operations SET status='synced' WHERE operation_id=?1",
            params![operation_id],
        )
        .map_err(|e| e.to_string())?;
        Ok("synced".into())
    } else {
        let db = open_cache(&path)?;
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
    if draft.attachments.is_empty() {
        return builder
            .header(ContentType::TEXT_PLAIN)
            .body(draft.body)
            .map_err(|e| e.to_string());
    }
    use lettre::message::{Attachment, MultiPart, SinglePart};
    let mut total = 0usize;
    let mut multipart = MultiPart::mixed().singlepart(SinglePart::plain(draft.body));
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
#[tauri::command]
async fn send_smtp_message(
    account_key: String,
    operation_id: String,
    draft: OutgoingDraft,
    draft_id: String,
    app_handle: tauri::AppHandle,
) -> Result<SubmissionResult, String> {
    use lettre::Transport;
    use rusqlite::OptionalExtension;
    let sync_app = app_handle.clone();
    let result=tokio::task::spawn_blocking(move || -> Result<SubmissionResult,String> {
        let path=cache_path(&app_handle)?;
        let db=open_cache(&path)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS outgoing_operations(operation_id TEXT PRIMARY KEY, account_key TEXT NOT NULL, raw BLOB NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()), error TEXT);").map_err(|e|e.to_string())?;
        let existing:Option<String>=db.query_row("SELECT status FROM outgoing_operations WHERE operation_id=?1",params![operation_id],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        if let Some(status)=existing {return Ok(SubmissionResult{operation_id,status});}
        let raw_config:String=db.query_row("SELECT payload FROM settings WHERE key=?1",params![account_key],|r|r.get(0)).map_err(|_|"SMTP settings missing".to_string())?;
        let config:SmtpConfig=serde_json::from_str(&raw_config).map_err(|e|e.to_string())?;
        let password=load_smtp_password(account_key.clone())?.ok_or("SMTP password missing")?;
        let transport=smtp_transport(&config,password)?;
        let payload=serde_json::to_string(&draft).map_err(|e|e.to_string())?;
        let mut draft=draft;
        let name=config.display_name.trim();
        if name.contains(['\r','\n']) {return Err("Invalid sender name".into());}
        let address:lettre::Address=config.login.parse::<lettre::Address>().map_err(|e|e.to_string())?;
        let from=lettre::message::Mailbox::new(if name.is_empty(){None}else{Some(name.to_owned())},address);
        let signature=config.signature.trim();
        if !signature.is_empty() && !draft.body.trim_end().ends_with(signature) {
            draft.body=format!("{}\n\n-- \n{}",draft.body.trim_end(),signature);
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
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES(?1,?2,?3,'sending')",params![operation_id,account_key,raw]).map_err(|e|e.to_string())?;
        db.execute_batch("COMMIT").map_err(|e|e.to_string())?;
        let _=app_handle.emit("outgoing-operation-changed",());
        let (status,error)=match transport.send(&message){
            Ok(_)=>("accepted",None),
            Err(e)=>("uncertain",Some(e.to_string())),
        };
        if db.execute("UPDATE outgoing_operations SET status=?2,error=?3 WHERE operation_id=?1 AND status='sending'",params![operation_id,status,error]).is_err(){return Ok(SubmissionResult{operation_id,status:"uncertain".into()});}
        let _=app_handle.emit("outgoing-operation-changed",());
        Ok(SubmissionResult{operation_id,status:status.into()})
    }).await.map_err(|e|e.to_string())??;
    if result.status == "accepted" {
        let id = result.operation_id.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = reconcile_sent_message(id, sync_app).await {
                log::warn!("Immediate Sent reconciliation: {}", e);
            }
        });
    }
    Ok(result)
}

#[tauri::command]
fn store_smtp_password(account_key: String, password: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        security_framework::passwords::set_generic_password(
            "Barabachka.SMTP",
            &account_key,
            password.as_bytes(),
        )
        .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (account_key, password);
        Err("SMTP password storage is unavailable on this platform".into())
    }
}
#[tauri::command]
fn load_smtp_password(account_key: String) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        match security_framework::passwords::get_generic_password("Barabachka.SMTP", &account_key) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| e.to_string()),
            Err(e) if e.code() == -25300 => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = account_key;
        Ok(None)
    }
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Listener::default())
        .setup(|app| {
            let path = cache_path(app.handle()).map_err(std::io::Error::other)?;
            let document_path = path.clone();
            tauri::async_runtime::spawn(outgoing_sync_worker(app.handle().clone()));
            tauri::async_runtime::spawn(mail_move_worker(app.handle().clone()));
            tauri::async_runtime::spawn(async move {
                loop {
                    let p = path.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Err(e) = process_selected_folders(&p) {
                            log::warn!("Background MIME: {}", e);
                        }
                    })
                    .await;
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
            });
            // Separate single-worker document extraction from the MIME/IMAP work loop.
            // CPU-heavy document parsers must not stall processing newly synchronized messages.
            tauri::async_runtime::spawn(async move {
                loop {
                    let p = document_path.clone();
                    let _ = tokio::task::spawn_blocking(move || match open_cache(&p) {
                        Ok(mut db) => {
                            if let Err(e) = document_extraction::process_selected(&mut db) {
                                log::warn!("Document extraction: {}", e);
                            }
                            if let Err(e) = identification::resolve_clients(&db) {
                                log::warn!("Client resolution: {}", e);
                            }
                        }
                        Err(e) => log::warn!("Document cache: {}", e),
                    })
                    .await;
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
            });
            let enrich_path = cache_path(app.handle()).map_err(std::io::Error::other)?;
            tauri::async_runtime::spawn(async move {
                loop {
                    let p = enrich_path.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Ok(db) = open_cache(&p) {
                            let _ = enrich_clients(&db);
                        }
                    })
                    .await;
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            crm_link_contact,
            crm_invoice_mail,
            crm_enrich,
            crm_contact,
            outgoing_draft_submission,
            local_sent_messages,
            list_outgoing_operations,
            save_outgoing_draft,
            list_outgoing_drafts,
            discard_outgoing_draft,
            reconcile_sent_message,
            send_smtp_message,
            store_smtp_password,
            load_smtp_password,
            test_smtp_connection,
            test_imap_connection,
            start_listening,
            prioritize_mail_folder,
            clear_priority_mail_folder,
            stop_listening,
            list_folders,
            read_email,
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
            search_cache,
            search_cache_page,
            contact_history_page,
            contact_history_attachments,
            mark_star,
            stage_mail_move,
            enqueue_mail_move,
            mail_move_recovery_status,
            local_mail_moves,
            clear_local_mail_move,
            move_mail,
            list_attachments,
            preview_attachment_bytes,
            export_attachment,
            export_remote_attachment,
            storage_usage,
            compact_storage,
            reclaim_storage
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
struct Listener(Mutex<HashMap<String, JoinHandle<()>>>);

#[derive(Clone, Serialize, Deserialize)]
struct Incoming {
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
        loop {
            let result:Result<(),String>=async {
                    let tcp=tokio::time::timeout(Duration::from_secs(30),TcpStream::connect((host.as_str(),port))).await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?;
                    let tls=tokio::time::timeout(Duration::from_secs(30),TlsConnector::new().connect(host.as_str(),tcp.compat())).await.map_err(|_|"IMAP TLS timeout".to_string())?.map_err(|e|e.to_string())?;
                    let mut session=tokio::time::timeout(Duration::from_secs(30),Client::new(tls).login(&login,&password)).await.map_err(|_|"IMAP login timeout".to_string())?.map_err(|(e,_)|e.to_string())?;
                    let caps=tokio::time::timeout(Duration::from_secs(30),session.capabilities()).await.map_err(|_|"IMAP CAPABILITY timeout".to_string())?.map_err(|e|e.to_string())?;
                    let mailbox=tokio::time::timeout(Duration::from_secs(30),session.examine(&folder)).await.map_err(|_|"IMAP EXAMINE timeout".to_string())?.map_err(|e|e.to_string())?;
                    let validity=mailbox.uid_validity.ok_or("Missing UIDVALIDITY")?;
                    loop {
                        let ids=tokio::time::timeout(Duration::from_secs(30),session.uid_search("ALL")).await.map_err(|_|"UID SEARCH ALL timeout".to_string())?.map_err(|e|e.to_string())?;
                        // Publish only a bounded set of unknown headers, newest first.
                        let known:HashSet<u32>={
                            let db=open_cache(&db_path)?;
                            let mut stmt=db.prepare("SELECT uid FROM headers WHERE account=?1 AND folder=?2 AND validity=?3").map_err(|e|e.to_string())?;
                            let rows=stmt.query_map(params![account_key,folder,validity],|r|r.get::<_,u32>(0)).map_err(|e|e.to_string())?;
                            rows.collect::<Result<HashSet<_>,_>>().map_err(|e|e.to_string())?
                        };
                        let mut pending:Vec<u32>=ids.difference(&known).copied().collect();
                        pending.sort_unstable_by(|a,b|b.cmp(a));
                        pending.truncate(10);
                        if !pending.is_empty() {
                            let sequence=pending.iter().map(|uid|uid.to_string()).collect::<Vec<_>>().join(",");
                            let mut stream=session.uid_fetch(sequence,"(UID ENVELOPE FLAGS)").await.map_err(|e|e.to_string())?;
                            while let Some(item)=stream.try_next().await.map_err(|e|e.to_string())? {
                                let Some(uid)=item.uid else {continue;};
                                if !pending.contains(&uid){continue;}
                                let Some(env)=item.envelope() else{continue;};
                                let from=env.from.as_ref().and_then(|v|v.first());
                                let decode=|v:Option<&[u8]>|v.map(decode_header).unwrap_or_default();
                                let address=from.map(|a|format!("{}@{}",decode(a.mailbox.as_deref()),decode(a.host.as_deref()))).unwrap_or_default();
                                let name=from.map(|a|decode(a.name.as_deref())).unwrap_or_default();
                                let payload=Incoming{to:Vec::new(),cc:Vec::new(),reply_to:Vec::new(),thread_metadata_indexed:false,thread_metadata_version:0,references:String::new(),message_id:decode(env.message_id.as_deref()),in_reply_to:decode(env.in_reply_to.as_deref()),preview:String::new(),account:task_token.clone(),key:format!("{}:{}",validity,uid),sender:if name.is_empty(){address.clone()}else{name},address,subject:decode(env.subject.as_deref()),date:decode(env.date.as_deref()),unread:!item.flags().any(|f|f==async_imap::types::Flag::Seen),answered:item.flags().any(|f|f==async_imap::types::Flag::Answered),starred:item.flags().any(|f|f==async_imap::types::Flag::Flagged),folder:folder.clone(),uid,validity};
                                let db=open_cache(&db_path)?;
                                let changed=db.execute("INSERT OR IGNORE INTO headers(account,folder,validity,uid,payload,date_utc) VALUES (?1,?2,?3,?4,?5,?6)",params![account_key,folder,validity,uid,serde_json::to_string(&payload).map_err(|e|e.to_string())?,mailparse::dateparse(&payload.date).unwrap_or(0)]).map_err(|e|e.to_string())?;
                                if changed>0{let _=app_handle.emit("new-email",payload);}
                            }
                        }
                        // Publish new headers before expensive mailbox-wide flag reconciliation.
                        mail_sync::reconcile_flags(&mut session,&db_path,&account_key,&folder,validity,&ids,&task_token,&app_handle).await?;
                        retry=5;
                        if caps.has_str("IDLE") {
                            let mut idle=session.idle();
                            tokio::time::timeout(Duration::from_secs(30),idle.init()).await.map_err(|_|"IMAP IDLE init timeout".to_string())?.map_err(|e|e.to_string())?;
                            {let (wait,_interrupt)=idle.wait_with_timeout(Duration::from_secs(60));wait.await.map_err(|e|e.to_string())?;}
                            session=tokio::time::timeout(Duration::from_secs(30),idle.done()).await.map_err(|_|"IMAP IDLE done timeout".to_string())?.map_err(|e|e.to_string())?;
                        }else{
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                    }
                }.await;
            if let Err(error) = result {
                log::warn!("Live IMAP [{} / {}]: {}", login, folder, error);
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
        // Keep INBOX listeners responsive; rotate other folders through a bounded pool.
        static BACKGROUND_SLOTS: std::sync::OnceLock<tokio::sync::Semaphore> =
            std::sync::OnceLock::new();
        let background = !folder.eq_ignore_ascii_case("INBOX");
        let mut retry_delay = 5u64;
        let mut last_progress: Option<(usize, usize)> = None;
        loop {
            let mut background_caught_up = false;
            let result: Result<(), String> = async {
                let _permit = if background { Some(BACKGROUND_SLOTS.get_or_init(|| tokio::sync::Semaphore::new(1)).acquire().await.map_err(|e| e.to_string())?) } else { None };
                let tcp = tokio::time::timeout(Duration::from_secs(30), TcpStream::connect((host.as_str(), port)))
                    .await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
                let tls = tokio::time::timeout(Duration::from_secs(30), TlsConnector::new().connect(host.as_str(), tcp.compat())).await.map_err(|_| "IMAP TLS timeout".to_string())?.map_err(|e| e.to_string())?;
                let mut session = tokio::time::timeout(Duration::from_secs(30), Client::new(tls).login(&login, &password)).await.map_err(|_| "IMAP login timeout".to_string())?.map_err(|(e, _)| e.to_string())?;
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
                if seen.iter().any(|(v, _)| *v != validity) || { let db=open_cache(&db_path)?; db.query_row("SELECT EXISTS(SELECT 1 FROM headers WHERE account=?1 AND folder=?2 AND validity<>?3)",params![account_key,folder,validity],|r|r.get::<_,bool>(0)).map_err(|e|e.to_string())? } {
                    {
                    let db = open_cache(&db_path)?;
                    db.execute("DELETE FROM headers WHERE account=?1 AND folder=?2 AND validity<>?3", params![account_key, folder, validity]).map_err(|e| e.to_string())?;
                    }
                    seen.retain(|(v, _)| *v == validity);
                    let _ = app_handle.emit("imap-cache-reset", &task_token);
                }
                loop {
                    let keep_content = folder_keeps_content(&db_path,&account_key,&folder)?;
                    if last_policy.is_some_and(|previous| previous != keep_content) {
                        seen.clear();
                    }
                    last_policy = Some(keep_content);
                    // Index the entire mailbox; the date window is not a storage boundary.
                    let mut ids = tokio::time::timeout(Duration::from_secs(30),session.uid_search("ALL")).await.map_err(|_|"UID SEARCH ALL timeout".to_string())?.map_err(|e|e.to_string())?;
                    // Search pending originals independently of the normal history window.
                    for search in pending_message_searches(&db_path,&account_key,&folder)? {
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
                    let total=ids.len();
                    let mut pending: Vec<_> = ids.iter().copied().filter(|uid| !seen.contains(&(validity, *uid))).collect();
                    // Newest messages first. Yield between bounded batches during backfill.
                    pending.sort_unstable_by(|a,b| b.cmp(a));
                    let backfill_remaining = pending.len() > 25;
                    let mut completed=total-pending.len();
                    let mut report=|completed:usize| { if last_progress==Some((total,completed)){return;} last_progress=Some((total,completed)); let payload=serde_json::json!({"account":login,"folder":folder,"total":total,"completed":completed,"status":if completed==total {"ready"}else{"syncing"}}); if completed==total || completed%25==0 { if let Ok(db)=open_cache(&db_path) { let _=db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES (?1,?2)",params![format!("mail-sync:{}",serde_json::json!([account_key,folder])),payload.to_string()]); } } let _=app_handle.emit("mail-sync-progress",payload); };
                    report(completed);
                    pending.truncate(25);
                    let mut batch_count=0usize;
                    for uid in pending {
                        if background { tokio::time::sleep(Duration::from_millis(100)).await; } else { tokio::task::yield_now().await; }
                        let need_raw = keep_content && (!has_raw(&db_path,&account_key,&folder,validity,uid)? || cached_body(&db_path,&account_key,&folder,validity,uid)?.is_none());
                        let query = if need_raw { "(UID ENVELOPE FLAGS BODYSTRUCTURE BODY.PEEK[])" } else { "(UID ENVELOPE FLAGS BODYSTRUCTURE)" };
                        let mut stream = session.uid_fetch(uid.to_string(), query).await.map_err(|e| e.to_string())?;
                        let mut indexed_payload = None;
                        while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
                            let Some(env) = item.envelope() else { continue };
                            let from = env.from.as_ref().and_then(|v| v.first());
                            let decode = |v: Option<&[u8]>| v.map(decode_header).unwrap_or_default();
                            let address = from.map(|a| format!("{}@{}", decode(a.mailbox.as_deref()), decode(a.host.as_deref()))).unwrap_or_default();
                            let name = from.map(|a| decode(a.name.as_deref())).unwrap_or_default();
                            let payload = Incoming {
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
                            let _ = app_handle.emit("new-email", &payload);
                            if let Some(raw)=item.body() {
                                if keep_content && folder_keeps_content(&db_path,&account_key,&folder)? {
                                    save_raw(&db_path,&account_key,&folder,validity,uid,raw)?;
                                }
                                if let Ok(parsed)=mailparse::parse_mail(raw) {
                                    let body=MailBody{text:mime_body(&parsed,"text/plain").unwrap_or_default(),html:mime_body(&parsed,"text/html")};
                                    save_body(&db_path,&account_key,&folder,validity,uid,&body)?;
                                }
                            }
                            indexed_payload=Some(payload);
                        }
                        drop(stream);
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
                            if !keep_content && cached_body(&db_path,&account_key,&folder,validity,uid)?.is_none() {
                                let body=fetch_indexed_text(&mut session,&db_path,&account_key,&folder,validity,uid).await?;
                                save_body(&db_path,&account_key,&folder,validity,uid,&body)?;
                            }
                            if let Some(body)=cached_body(&db_path,&account_key,&folder,validity,uid)? { payload.preview=mail_preview(&body.text); }
                            let (unread,starred)=save_header(&db_path,&account_key,&payload)?;
                            payload.unread=unread;
                            payload.starred=starred;
                            payload.preview.clear();
                            app_handle.emit("new-email", payload).map_err(|e| e.to_string())?;
                            seen.insert((validity, uid));
                            completed+=1;
                            batch_count+=1;
                            if completed==total || batch_count%5==0 { report(completed); }
                        }
                    }
                    if batch_count%5!=0 && completed!=total { report(completed); }
                    mail_sync::reconcile_flags(&mut session,&db_path,&account_key,&folder,validity,&ids,&task_token,&app_handle).await?;
                    if background {
                        background_caught_up=completed==total;
                        let _ = session.logout().await;
                        return Ok(());
                    }
                    if backfill_remaining {
                        tokio::time::sleep(Duration::from_millis(750)).await;
                        continue;
                    }
                    let mut idle = session.idle();
                    tokio::time::timeout(Duration::from_secs(30),idle.init()).await.map_err(|_|"IMAP IDLE init timeout".to_string())?.map_err(|e|e.to_string())?;
                    {
                        let (wait, _interrupt) = idle.wait_with_timeout(Duration::from_secs(60));
                        wait.await.map_err(|e| e.to_string())?;
                    }
                    session = tokio::time::timeout(Duration::from_secs(30),idle.done()).await.map_err(|_|"IMAP IDLE done timeout".to_string())?.map_err(|e|e.to_string())?;
                }
            }.await;
            let delay = if let Err(error) = result {
                last_progress = None;
                log::warn!("IMAP listener [{} / {}]: {}", login, folder, error);
                eprintln!("IMAP listener [{} / {}]: {}", login, folder, error);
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
                // Refresh inactive folders more frequently to discover remote moves.
                if background_caught_up {
                    5
                } else if background {
                    5
                } else {
                    5
                }
            };
            tokio::time::sleep(Duration::from_secs(delay)).await;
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
        let db = open_cache(path)?;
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
) -> Result<MailBody, String> {
    let path = cache_path(&app_handle)?;
    let account = serde_json::json!([host, port, login]).to_string();
    if let Some(body) = cached_body(&path, &account, &folder, validity, uid)? {
        return Ok(body);
    }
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
    if !folder_keeps_content(&path, &account, &folder)? {
        // Refresh metadata before fetching any text, including messages not yet indexed.
        {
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
        let _ = session.logout().await;
        save_body(&path, &account, &folder, validity, uid, &result)?;
        return Ok(result);
    }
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
        let parsed = mailparse::parse_mail(raw).map_err(|e| e.to_string())?;
        MailBody {
            text: mime_body(&parsed, "text/plain").unwrap_or_default(),
            html: mime_body(&parsed, "text/html"),
        }
    };
    let _ = session.logout().await;
    save_body(&path, &account, &folder, validity, uid, &result)?;
    Ok(result)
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
fn open_cache(path: &std::path::Path) -> Result<Connection, String> {
    let db = Connection::open(path).map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA foreign_keys=ON;")
        .map_err(|e| e.to_string())?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version == 16 {
        return Ok(db);
    }
    if version > 16 {
        return Err("Unsupported newer cache schema".into());
    }
    static MIGRATION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _migration_guard = MIGRATION_LOCK.lock().map_err(|e| e.to_string())?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version == 16 {
        return Ok(db);
    }
    if version > 16 {
        return Err("Unsupported newer cache schema".into());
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
    Ok(db)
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
    tx.execute("INSERT OR REPLACE INTO headers(account,folder,validity,uid,payload,date_utc) VALUES (?1,?2,?3,?4,?5,?6)", params![account,item.folder,item.validity,item.uid,serde_json::to_string(&item).map_err(|e| e.to_string())?,mailparse::dateparse(&item.date).unwrap_or(0)]).map_err(|e| e.to_string())?;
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
    let db = open_cache(path)?;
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

fn split_mail_text(text: &str) -> Vec<MailSegment> {
    let mut result: Vec<MailSegment> = Vec::new();
    let mut quoted_tail = false;
    let mut signature = false;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim();
        let lower = trimmed.to_lowercase();
        let marker = lower.trim_matches('-').trim();
        if trimmed.starts_with("--")
            && trimmed.ends_with("--")
            && matches!(
                marker,
                "исходное письмо" | "исходное сообщение" | "original message" | "forwarded message"
            )
        {
            quoted_tail = true;
            signature = false;
        }
        if line.trim_end() == "--" {
            signature = true;
            quoted_tail = false;
        }
        let reply_header = (trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
            && lower.ends_with("пишет:"))
            || (lower.starts_with("on ") && lower.ends_with(" wrote:"));
        if reply_header {
            signature = false;
        }
        let kind = if trimmed.starts_with('>') || quoted_tail || reply_header {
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

fn save_body(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    body: &MailBody,
) -> Result<(), String> {
    let mut db = open_cache(path)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO bodies VALUES (?1,?2,?3,?4,?5)",
        params![
            account,
            folder,
            validity,
            uid,
            serde_json::to_string(body).map_err(|e| e.to_string())?
        ],
    )
    .map_err(|e| e.to_string())?;
    let payload = serde_json::to_string(&split_mail_text(&body.text)).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO mail_body_segments VALUES(?1,?2,?3,?4,2,?5)",
        params![account, folder, validity, uid, payload],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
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
    use rusqlite::OptionalExtension;
    let account = serde_json::json!([host, port, login]).to_string();
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let cached:Option<String>=tx.query_row("SELECT payload FROM mail_body_segments WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND parser_version=2",params![account,folder,validity,uid],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    if let Some(payload) = cached {
        return serde_json::from_str(&payload).map_err(|e| e.to_string());
    }
    let raw: String = tx
        .query_row(
            "SELECT payload FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let body: MailBody = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let segments = split_mail_text(&body.text);
    let payload = serde_json::to_string(&segments).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO mail_body_segments VALUES(?1,?2,?3,?4,2,?5)",
        params![account, folder, validity, uid, payload],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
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
// Only report reclaimable originals with a complete remote index and no dependent records.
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

#[derive(Serialize)]
struct StorageUsage {
    database_bytes: u64,
    wal_bytes: u64,
    reusable_bytes: u64,
    raw_bytes: i64,
    attachment_bytes: i64,
    reclaimable_messages: i64,
    reclaimable_bytes: i64,
}

// Explicit maintenance only: never compact automatically on startup or folder changes.
#[tauri::command]
async fn compact_storage(app_handle: tauri::AppHandle) -> Result<(), String> {
    let path = cache_path(&app_handle)?;
    tokio::task::spawn_blocking(move || {
        let db = open_cache(&path)?;
        let (busy, _, _): (i64, i64, i64) = db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|e| e.to_string())?;
        if busy != 0 {
            return Err("Database busy; retry later".into());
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

// Verify byte-for-byte recoverability before removing an unprocessed local original.
#[tauri::command]
async fn reclaim_storage(app_handle: tauri::AppHandle) -> Result<u64, String> {
    let path = cache_path(&app_handle)?;
    let candidates: Vec<(String, String, String, u32, u32)> = {
        let db = open_cache(&path)?;
        let mut stmt=db.prepare(&format!("SELECT m.id,l.account,l.folder,l.validity,l.uid FROM mail_locations l JOIN mail_messages m ON m.id=l.message_id WHERE m.id IN (SELECT m.id {RECLAIMABLE_RAW}) ORDER BY m.id LIMIT 20")).map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    let mut reclaimed = 0u64;
    for (id, account, folder, validity, uid) in candidates {
        let (host, port, login): (String, u16, String) =
            serde_json::from_str(&account).map_err(|e| e.to_string())?;
        let Some(password) = load_password(login.clone())? else {
            continue;
        };
        let verified: Result<Vec<u8>, String> = async {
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
            let raw = {
                let mut stream = session
                    .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
                    .await
                    .map_err(|e| e.to_string())?;
                let mut raw = None;
                while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
                    if item.uid == Some(uid) {
                        if let Some(bytes) = item.body() {
                            raw = Some(bytes.to_vec());
                        }
                    }
                }
                raw.ok_or("Original unavailable")?
            };
            let _ = session.logout().await;
            Ok(raw)
        }
        .await;
        let Ok(raw) = verified else {
            continue;
        };
        let mut db = open_cache(&path)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        // Restrict to a single location: shared originals require verification of every location.
        let eligible:bool=tx.query_row(&format!("SELECT EXISTS(SELECT 1 {RECLAIMABLE_RAW} AND m.id=?1 AND m.raw=?2 AND (SELECT count(*) FROM mail_locations WHERE message_id=m.id)=1 AND EXISTS(SELECT 1 FROM mail_locations WHERE message_id=m.id AND account=?3 AND folder=?4 AND validity=?5 AND uid=?6))"),params![id,raw,account,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())?;
        if !eligible {
            continue;
        }
        tx.execute("DELETE FROM processing_jobs WHERE message_id=?1", [&id])
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM mail_locations WHERE message_id=?1", [&id])
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM mail_messages WHERE id=?1", [&id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        reclaimed += 1;
    }
    Ok(reclaimed)
}

#[tauri::command(async)]
fn storage_usage(app_handle: tauri::AppHandle) -> Result<StorageUsage, String> {
    let path = cache_path(&app_handle)?;
    let db = open_cache(&path)?;
    let page_size: u64 = db
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let free: u64 = db
        .query_row("PRAGMA freelist_count", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let raw_bytes = db
        .query_row(
            "SELECT coalesce(sum(length(raw)),0) FROM mail_messages",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let attachment_bytes = db
        .query_row(
            "SELECT coalesce(sum(length(content)),0) FROM attachments",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let (reclaimable_messages, reclaimable_bytes) = db
        .query_row(
            &format!("SELECT count(*),coalesce(sum(length(m.raw)),0) {RECLAIMABLE_RAW}"),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    Ok(StorageUsage {
        database_bytes: std::fs::metadata(&path).map_err(|e| e.to_string())?.len(),
        wal_bytes: std::fs::metadata(std::path::PathBuf::from(wal))
            .map(|m| m.len())
            .unwrap_or(0),
        reusable_bytes: page_size.saturating_mul(free),
        raw_bytes,
        attachment_bytes,
        reclaimable_messages,
        reclaimable_bytes,
    })
}

#[tauri::command]
fn save_setting(key: String, payload: String, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute(
        "INSERT OR REPLACE INTO settings VALUES (?1,?2)",
        params![key, payload],
    )
    .map_err(|e| e.to_string())?;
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
        .prepare("SELECT payload FROM headers WHERE account=?1 ORDER BY uid")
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
    validity: u32,
    starred: i64,
    date_utc: i64,
    uid: u32,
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
    let size = limit.unwrap_or(100).clamp(1, 500) as usize;
    let validity: Option<u32> = db
        .query_row(
            "SELECT MAX(validity) FROM headers WHERE account=?1 AND folder=?2",
            params![account, folder],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let Some(validity) = validity else {
        return Ok(MailPage {
            items: Vec::new(),
            next_cursor: None,
        });
    };
    if cursor.as_ref().is_some_and(|c| c.validity != validity) {
        return Err("Mailbox generation changed; reload first page".into());
    }
    let mut stmt=db.prepare("SELECT payload,0+0,date_utc,uid FROM headers h WHERE account=?1 AND folder=?2 AND validity=?3 AND NOT EXISTS(SELECT 1 FROM missing_mail_locations m WHERE m.account=h.account AND m.folder=h.folder AND m.validity=h.validity AND m.uid=h.uid) AND (?4 IS NULL OR (0+0,date_utc,uid)<(?4,?5,?6)) ORDER BY 0+0 DESC,date_utc DESC,uid DESC LIMIT ?7").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(
            params![
                account,
                folder,
                validity,
                cursor.as_ref().map(|c| c.starred),
                cursor.as_ref().map(|c| c.date_utc),
                cursor.as_ref().map(|c| c.uid),
                size + 1
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, u32>(3)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut last = None;
    let mut has_more = false;
    for row in rows {
        let (payload, starred, date_utc, uid) = row.map_err(|e| e.to_string())?;
        if items.len() == size {
            has_more = true;
            break;
        }
        let mut item: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
        item.preview.clear();
        items.push(item);
        last = Some(MailPageCursor {
            validity,
            starred,
            date_utc,
            uid,
        });
    }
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
    let db = open_cache(&cache_path(&app_handle)?)?;
    let account = serde_json::json!([host, port, login]).to_string();
    let mut stmt=db.prepare("SELECT h.folder,COUNT(*),SUM(CASE WHEN json_extract(h.payload,'$.unread')=1 THEN 1 ELSE 0 END) FROM headers h JOIN (SELECT folder,MAX(validity) AS validity FROM headers WHERE account=?1 GROUP BY folder) v ON h.folder=v.folder AND h.validity=v.validity WHERE h.account=?1 AND NOT EXISTS(SELECT 1 FROM missing_mail_locations m WHERE m.account=h.account AND m.folder=h.folder AND m.validity=h.validity AND m.uid=h.uid) GROUP BY h.folder ORDER BY h.folder").map_err(|e|e.to_string())?;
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
    let mut stmt=db.prepare("SELECT h.payload,h.account,h.folder,h.validity,h.uid,0+0,h.date_utc FROM headers h WHERE h.account IN (SELECT value FROM json_each(?1)) AND upper(h.folder)='INBOX' AND h.validity=(SELECT MAX(v.validity) FROM headers v WHERE v.account=h.account AND v.folder=h.folder) AND NOT EXISTS(SELECT 1 FROM missing_mail_locations m WHERE m.account=h.account AND m.folder=h.folder AND m.validity=h.validity AND m.uid=h.uid) AND (?2 IS NULL OR (0+0,h.date_utc,h.account,h.folder,h.validity,h.uid)<(?2,?3,?4,?5,?6,?7)) ORDER BY 0+0 DESC,h.date_utc DESC,h.account DESC,h.folder DESC,h.validity DESC,h.uid DESC LIMIT ?8").map_err(|e|e.to_string())?;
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
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    let payload: String = tx
        .query_row(
            "SELECT payload FROM headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let seed: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
    let mut members = HashSet::from([(seed.folder.clone(), seed.validity, seed.uid)]);
    let mut queue = vec![seed];
    let mut visited = HashSet::new();
    {
        let mut stmt = tx.prepare("SELECT h.payload FROM mail_thread_keys k JOIN headers h USING(account,folder,validity,uid) WHERE k.account=?1 AND k.thread_key=?2 ORDER BY h.folder,h.validity,h.uid").map_err(|e|e.to_string())?;
        let mut cursor = 0;
        while cursor < queue.len() {
            for id in incoming_thread_ids(&queue[cursor]) {
                if !visited.insert(id.clone()) {
                    continue;
                }
                let rows = stmt
                    .query_map(params![account, id], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                for row in rows {
                    let item: Incoming = serde_json::from_str(&row.map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                    if members.insert((item.folder.clone(), item.validity, item.uid)) {
                        queue.push(item);
                    }
                }
            }
            cursor += 1;
        }
    }
    for item in &mut queue {
        use rusqlite::OptionalExtension;
        let body:Option<String>=tx.query_row("SELECT payload FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,item.folder,item.validity,item.uid],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        if let Some(body) = body.and_then(|raw| serde_json::from_str::<MailBody>(&raw).ok()) {
            item.preview = mail_preview(&body.text);
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    // Prefer a live location over an archived copy when deduplicating thread display.
    let mut missing = HashSet::new();
    {
        let mut stmt = db
            .prepare("SELECT folder,validity,uid FROM missing_mail_locations WHERE account=?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([&account], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, u32>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            missing.insert(row.map_err(|e| e.to_string())?);
        }
    }
    queue.sort_by_key(|item| missing.contains(&(item.folder.clone(), item.validity, item.uid)));
    let mut unique = HashSet::new();
    Ok(queue
        .into_iter()
        .filter(|item| {
            thread_ids(&item.message_id)
                .into_iter()
                .next()
                .map_or(true, |id| unique.insert(id))
        })
        .collect())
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
    #[cfg(target_os = "macos")]
    {
        security_framework::passwords::set_generic_password(
            "Barabachka.IMAP",
            &login,
            password.as_bytes(),
        )
        .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (login, password);
        Err("Persistent credentials require macOS Keychain".into())
    }
}
#[tauri::command]
fn load_password(login: String) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        match security_framework::passwords::get_generic_password("Barabachka.IMAP", &login) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| e.to_string()),
            Err(e) if e.code() == -25300 => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = login;
        Ok(None)
    }
}
#[tauri::command]
fn forget_password(login: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        match security_framework::passwords::delete_generic_password("Barabachka.IMAP", &login) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == -25300 => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = login;
        Ok(())
    }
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
    tx.commit().map_err(|e| e.to_string())
}
#[tauri::command]
fn backup_cache(app_handle: tauri::AppHandle) -> Result<String, String> {
    let path = cache_path(&app_handle)?;
    let dir = path
        .parent()
        .ok_or("Missing cache directory")?
        .join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let target = dir.join(format!("mail-{stamp}.sqlite3"));
    let db = open_cache(&path)?;
    db.execute("VACUUM INTO ?1", params![target.to_string_lossy().as_ref()])
        .map_err(|e| e.to_string())?;
    Ok(target.to_string_lossy().into_owned())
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
        let mut stmt=db.prepare("WITH matches AS (SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?1 AND account=?2 UNION SELECT account,folder,validity,uid FROM remote_mime_parts WHERE account=?2 AND is_attachment=1 AND instr(lower(filename),lower(?3))>0 UNION SELECT l.account,l.folder,l.validity,l.uid FROM mail_locations l JOIN attachments a ON a.message_id=l.message_id WHERE l.account=?2 AND instr(lower(a.filename),lower(?3))>0) SELECT h.payload FROM matches m JOIN headers h USING(account,folder,validity,uid)").map_err(|e|e.to_string())?;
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
}

// Metadata only: do not parse MIME, fetch remote data or read attachment content.
#[tauri::command(async)]
fn contact_history_attachments(
    accounts: Vec<MailPageAccount>,
    locations: Vec<HistoryAttachmentLocation>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<HistoryAttachmentEntry>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT section,coalesce(filename,'attachment-'||section),mime_type,coalesce(encoded_size,0) FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND is_attachment=1 AND NOT (lower(coalesce(disposition,''))='inline' AND lower(mime_type) LIKE 'image/%') ORDER BY section").map_err(|e|e.to_string())?;
    // Prefer indexed MIME metadata; local fallback is used only without a remote structure.
    // Without MIME disposition/CID metadata, exclude images conservatively.
    let mut local_stmt=db.prepare("SELECT a.id,a.filename,a.mime_type,length(a.content) FROM mail_locations l JOIN attachments a ON a.message_id=l.message_id WHERE l.account=?1 AND l.folder=?2 AND l.validity=?3 AND l.uid=?4 AND lower(a.mime_type) NOT LIKE 'image/%' AND NOT EXISTS(SELECT 1 FROM remote_message_structure r WHERE r.account=l.account AND r.folder=l.folder AND r.validity=l.validity AND r.uid=l.uid AND r.structure='indexed-v1') ORDER BY a.part_path").map_err(|e|e.to_string())?;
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
        if files.is_empty() {
            let local = local_stmt
                .query_map(
                    params![key, location.folder, location.validity, location.uid],
                    |r| {
                        Ok(AttachmentInfo {
                            id: Some(r.get(0)?),
                            filename: r.get(1)?,
                            mime_type: r.get(2)?,
                            size: r.get(3)?,
                            section: None,
                            stored: true,
                        })
                    },
                )
                .map_err(|e| e.to_string())?;
            files = local
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
        }
        result.push(HistoryAttachmentEntry {
            login: location.login,
            folder: location.folder,
            validity: location.validity,
            uid: location.uid,
            files,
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
    let mut stmt=db.prepare("WITH related AS (SELECT lower(trim(?2)) AS email UNION SELECT c2.email FROM contacts c JOIN organization_contacts oc ON oc.contact_id=c.id JOIN organization_contacts oc2 ON oc2.organization_id=oc.organization_id JOIN contacts c2 ON c2.id=oc2.contact_id WHERE c.email=lower(trim(?2))) SELECT h.payload,h.account,h.folder,h.validity,h.uid,0,h.date_utc FROM headers h WHERE h.account IN (SELECT value FROM json_each(?1)) AND (lower(trim(json_extract(h.payload,'$.address'))) IN (SELECT email FROM related) OR EXISTS(SELECT 1 FROM json_each(h.payload,'$.to') WHERE lower(trim(value)) IN (SELECT email FROM related)) OR EXISTS(SELECT 1 FROM json_each(h.payload,'$.cc') WHERE lower(trim(value)) IN (SELECT email FROM related))) AND NOT EXISTS(SELECT 1 FROM missing_mail_locations m WHERE m.account=h.account AND m.folder=h.folder AND m.validity=h.validity AND m.uid=h.uid AND EXISTS(SELECT 1 FROM mail_locations old JOIN mail_locations current ON current.account=old.account AND current.message_id=old.message_id JOIN headers active ON active.account=current.account AND active.folder=current.folder AND active.validity=current.validity AND active.uid=current.uid WHERE old.account=h.account AND old.folder=h.folder AND old.validity=h.validity AND old.uid=h.uid AND NOT EXISTS(SELECT 1 FROM missing_mail_locations gone WHERE gone.account=current.account AND gone.folder=current.folder AND gone.validity=current.validity AND gone.uid=current.uid))) AND (?3 IS NULL OR (h.date_utc,h.account,h.folder,h.validity,h.uid)<(?3,?4,?5,?6,?7)) ORDER BY h.date_utc DESC,h.account DESC,h.folder DESC,h.validity DESC,h.uid DESC LIMIT ?8").map_err(|e|e.to_string())?;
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
    let db = open_cache(path)?;
    db.query_row("SELECT EXISTS(SELECT 1 FROM settings s JOIN json_each(s.payload) f WHERE s.key='processing-folders' AND json_extract(f.value,'$.account')=?1 AND json_extract(f.value,'$.folder')=?2 AND coalesce(json_extract(f.value,'$.mode'),'process') IN ('store','process'))", params![account,folder], |r|r.get(0)).map_err(|e|e.to_string())
}

fn process_selected_folders(path: &std::path::Path) -> Result<(), String> {
    // Yield background MIME processing while a user MOVE is waiting or executing.
    {
        let db = open_cache(path)?;
        let busy:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM settings WHERE key LIKE 'move-queue:%' OR key LIKE 'move-running:%')",[],|r|r.get(0)).map_err(|e|e.to_string())?;
        if busy {
            return Ok(());
        }
    }
    let mut db = open_cache(path)?;
    let ids = {
        let mut stmt = db.prepare("SELECT DISTINCT j.message_id FROM processing_jobs j JOIN mail_locations l ON l.message_id=j.message_id JOIN settings s ON s.key='processing-folders' JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process' AND j.kind='mime' AND j.version=1 AND (j.status='pending' OR (j.status='failed' AND j.attempts<3)) ORDER BY j.message_id LIMIT 20").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    for id in ids {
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
           AND j.kind='mime' AND j.version=1 AND j.status='completed'",
        [],
    )
    .map_err(|e| e.to_string())?;
    identification::process_selected(&mut db)?;
    Ok(())
}

fn collect_attachments(
    part: &mailparse::ParsedMail<'_>,
    path: &str,
    tx: &rusqlite::Transaction<'_>,
    id: &str,
) -> Result<(), String> {
    let disposition = part.get_content_disposition();
    let filename = disposition
        .params
        .get("filename")
        .or_else(|| part.ctype.params.get("name"));
    if filename.is_some() || disposition.disposition == mailparse::DispositionType::Attachment {
        let bytes = part.get_body_raw().map_err(|e| e.to_string())?;
        tx.execute("INSERT OR IGNORE INTO attachments(message_id,part_path,filename,mime_type,content) VALUES (?1,?2,?3,?4,?5)",
            params![id,path,decode_filename(filename.map(String::as_str).unwrap_or("attachment")),part.ctype.mimetype,bytes]).map_err(|e| e.to_string())?;
        return Ok(());
    }
    for (index, child) in part.subparts.iter().enumerate() {
        collect_attachments(child, &format!("{path}.{}", index + 1), tx, id)?;
    }
    Ok(())
}

fn process_mime(db: &mut Connection, id: &str) -> Result<(), String> {
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let done: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM processing_jobs WHERE message_id=?1 AND kind='mime' AND version=1 AND status='completed')", [id], |r|r.get(0)).map_err(|e|e.to_string())?;
    if done {
        return Ok(());
    }
    let raw: Vec<u8> = tx
        .query_row("SELECT raw FROM mail_messages WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    let parsed = mailparse::parse_mail(&raw).map_err(|e| e.to_string())?;
    collect_attachments(&parsed, "1", &tx, id)?;
    tx.execute("UPDATE processing_jobs SET status='completed',error=NULL,attempts=attempts+1 WHERE message_id=?1 AND kind='mime' AND version=1", [id]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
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
    cursor: Option<UnifiedMailCursor>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<UnifiedMailPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let size = limit.unwrap_or(100).clamp(1, 500) as usize;
    let terms = query
        .split_whitespace()
        .map(|s| format!("\"{}\"*", s.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ");
    if terms.is_empty() {
        return Ok(UnifiedMailPage {
            items: Vec::new(),
            next_cursor: None,
        });
    }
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
    let mut stmt=db.prepare("WITH allowed AS (SELECT value FROM json_each(?1)), matches AS (SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?2 AND account IN allowed UNION SELECT account,folder,validity,uid FROM remote_mime_parts WHERE account IN allowed AND is_attachment=1 AND instr(lower(filename),lower(?3))>0 UNION SELECT l.account,l.folder,l.validity,l.uid FROM mail_locations l JOIN attachments a ON a.message_id=l.message_id WHERE l.account IN allowed AND instr(lower(a.filename),lower(?3))>0 UNION SELECT l.account,l.folder,l.validity,l.uid FROM mail_locations l JOIN invoice_sources src ON src.message_id=l.message_id JOIN invoice_revisions rev ON rev.id=src.revision_id JOIN invoices i ON i.id=rev.invoice_id JOIN organizations o ON o.id=rev.buyer_id WHERE l.account IN allowed AND (instr(lower(i.number),lower(?3))>0 OR instr(o.inn,?3)>0 OR instr(lower(o.name),lower(?3))>0 OR EXISTS(SELECT 1 FROM invoice_items it WHERE it.revision_id=rev.id AND (instr(lower(it.code),lower(?3))>0 OR instr(lower(it.name),lower(?3))>0))) UNION SELECT l.account,l.folder,l.validity,l.uid FROM mail_locations l JOIN organization_messages om ON om.message_id=l.message_id JOIN organizations o ON o.id=om.organization_id WHERE l.account IN allowed AND (instr(o.inn,?3)>0 OR instr(lower(o.name),lower(?3))>0)) SELECT h.payload,h.account,h.folder,h.validity,h.uid,0+0,h.date_utc FROM matches JOIN headers h USING(account,folder,validity,uid) WHERE NOT EXISTS(SELECT 1 FROM missing_mail_locations m WHERE m.account=h.account AND m.folder=h.folder AND m.validity=h.validity AND m.uid=h.uid) AND (?4 IS NULL OR (0+0,h.date_utc,h.account,h.folder,h.validity,h.uid)<(?4,?5,?6,?7,?8,?9)) ORDER BY 0+0 DESC,h.date_utc DESC,h.account DESC,h.folder DESC,h.validity DESC,h.uid DESC LIMIT ?10").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map(
            params![
                keys_json,
                terms,
                query.trim(),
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

#[derive(Serialize)]
struct AttachmentInfo {
    id: Option<i64>,
    filename: String,
    mime_type: String,
    size: i64,
    section: Option<String>,
    stored: bool,
}

#[tauri::command]
fn list_attachments(
    host: String,
    port: u16,
    login: String,
    folder: String,
    validity: u32,
    uid: u32,
    app_handle: tauri::AppHandle,
) -> Result<Vec<AttachmentInfo>, String> {
    use rusqlite::OptionalExtension;
    let path = cache_path(&app_handle)?;
    let mut db = open_cache(&path)?;
    let account = serde_json::json!([host, port, login]).to_string();
    let id: Option<String> = db.query_row("SELECT message_id FROM mail_locations WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4", params![account,folder,validity,uid], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    if let Some(id) = id {
        if folder_keeps_content(&path, &account, &folder)? {
            process_mime(&mut db, &id)?;
        }
        let raw: Vec<u8> = db
            .query_row("SELECT raw FROM mail_messages WHERE id=?1", [&id], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        let mut inline_paths = HashSet::new();
        if let Ok(parsed) = mailparse::parse_mail(&raw) {
            inline_image_paths(&parsed, "1", &mut inline_paths);
        }
        let mut stmt = db.prepare("SELECT id,filename,mime_type,length(content),part_path FROM attachments WHERE message_id=?1 ORDER BY part_path").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([id], |r| {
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
    let mut stmt=db.prepare("SELECT section,coalesce(filename,'attachment-'||section),mime_type,coalesce(encoded_size,0) FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND is_attachment=1 AND NOT (lower(coalesce(disposition,\'\'))=\'inline\' AND lower(mime_type) LIKE \'image/%\') ORDER BY section").map_err(|e|e.to_string())?;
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
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (filename, content);
        Err("Preview requires macOS".into())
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

#[tauri::command]
async fn preview_attachment_bytes(
    id: i64,
    app_handle: tauri::AppHandle,
) -> Result<Vec<u8>, String> {
    tokio::task::spawn_blocking(move || {
        let db = open_cache(&cache_path(&app_handle)?)?;
        db.query_row(
            "SELECT content FROM attachments WHERE id=?1 AND length(content)<=16777216 AND lower(mime_type) IN ('application/pdf','image/png','image/jpeg','image/gif','image/webp')",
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
                "SELECT filename,content FROM attachments WHERE id=?1",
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
fn finish_move_dispatch(
    tx: &rusqlite::Transaction<'_>,
    account: &str,
    folder: &str,
    id: &str,
) -> Result<(), String> {
    tx.execute("DELETE FROM settings WHERE key IN (SELECT 'move-dispatch:' || json_array(account,source_folder,source_validity,source_uid) FROM pending_mail_moves WHERE account=?1 AND target_folder=?2 AND message_id=?3)",params![account,folder,id]).map_err(|e|e.to_string())?;
    // Queue keys use the UI login rather than the serialized backend account.
    // Remove review records only for the exact source identity and destination.
    tx.execute("DELETE FROM settings WHERE (key LIKE 'move-review:%' OR key LIKE 'move-running:%') AND json_valid(payload) AND EXISTS (SELECT 1 FROM pending_mail_moves p WHERE p.account=?1 AND p.target_folder=?2 AND p.message_id=?3 AND json_extract(settings.payload,'$.host')=json_extract(p.account,'$[0]') AND json_extract(settings.payload,'$.port')=json_extract(p.account,'$[1]') AND json_extract(settings.payload,'$.login')=json_extract(p.account,'$[2]') AND json_extract(settings.payload,'$.folder')=p.source_folder AND json_extract(settings.payload,'$.validity')=p.source_validity AND json_extract(settings.payload,'$.uid')=p.source_uid AND json_extract(settings.payload,'$.target')=p.target_folder)",params![account,folder,id]).map_err(|e|e.to_string())?;
    Ok(())
}

fn reconcile_pending_original(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    raw: &[u8],
) -> Result<bool, String> {
    use rusqlite::OptionalExtension;
    let mut db = open_cache(path)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let id:Option<String>=tx.query_row("SELECT p.message_id FROM pending_mail_moves p JOIN mail_messages m ON m.id=p.message_id WHERE p.account=?1 AND p.target_folder=?2 AND m.account=p.account AND m.raw=?3 LIMIT 1",params![account,folder,raw],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    if let Some(id) = id {
        tx.execute("INSERT OR REPLACE INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,?2,?3,?4,?5)",params![account,folder,validity,uid,id]).map_err(|e|e.to_string())?;
        finish_move_dispatch(&tx, account, folder, &id)?;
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
    tx.execute(
        "INSERT OR IGNORE INTO mail_messages(account,raw) VALUES (?1,?2)",
        params![account, raw],
    )
    .map_err(|e| e.to_string())?;
    let id: String = tx
        .query_row(
            "SELECT id FROM mail_messages WHERE account=?1 AND raw=?2",
            params![account, raw],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    tx.execute("INSERT OR REPLACE INTO mail_locations(account,folder,validity,uid,message_id) VALUES (?1,?2,?3,?4,?5)",params![account,folder,validity,uid,id]).map_err(|e|e.to_string())?;
    finish_move_dispatch(&tx, account, folder, &id)?;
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
    tx.commit().map_err(|e| e.to_string())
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
    Ok(())
}

fn has_raw(
    path: &std::path::Path,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
) -> Result<bool, String> {
    let db = open_cache(path)?;
    db.query_row("SELECT EXISTS(SELECT 1 FROM mail_locations l JOIN mail_messages m ON m.id=l.message_id WHERE l.account=?1 AND l.folder=?2 AND l.validity=?3 AND l.uid=?4 AND m.account=l.account)",params![account,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())
}

// Durable UI projection: never assign a synthetic IMAP UID to a destination.
#[derive(Deserialize)]
struct QueuedMove {
    host: String,
    port: u16,
    login: String,
    folder: String,
    uid: u32,
    validity: u32,
    target: String,
}

#[tauri::command(async)]
fn enqueue_mail_move(
    key: String,
    payload: String,
    operation: QueuedMove,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    // A source location may have only one outstanding operation, including uncertain ones.
    let expected = serde_json::json!([
        operation.login,
        operation.folder,
        operation.validity,
        operation.uid
    ])
    .to_string();
    if key != expected {
        return Err("MOVE identity mismatch".into());
    }
    let existing: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key IN (?1,?2,?3,?4))",
            params![
                format!("move-queue:{}", key),
                format!("move-running:{}", key),
                format!("move-review:{}", key),
                format!("local-move:{}", key)
            ],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if existing {
        return Err("MOVE already pending".into());
    }
    let job = serde_json::json!({"host":operation.host,"port":operation.port,"login":operation.login,"folder":operation.folder,"uid":operation.uid,"validity":operation.validity,"target":operation.target});
    tx.execute(
        "INSERT INTO settings(key,payload) VALUES(?1,?2)",
        params![format!("move-queue:{}", key), job.to_string()],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,?2)",
        params![format!("local-move:{}", key), payload],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    let _ = app_handle.emit("local-mail-moves-changed", ());
    Ok(())
}

async fn mail_move_worker(app: tauri::AppHandle) {
    // A running claim without a dispatch guard never reached native MOVE.
    // Keep ambiguous claims for review rather than replaying them.
    if let Ok(db) = cache_path(&app).and_then(|p| open_cache(&p)) {
        let _=db.execute("UPDATE settings SET key=replace(key,'move-running:','move-review:') WHERE key LIKE 'move-running:%'",[]);
    }
    loop {
        let jobs = (|| -> Result<Vec<(String, QueuedMove)>, String> {
            let db = open_cache(&cache_path(&app)?)?;
            let mut stmt = db
                .prepare(
                    "SELECT key,payload FROM settings WHERE key LIKE 'move-queue:%' ORDER BY key",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            let mut jobs = Vec::new();
            for row in rows {
                let (key, payload) = row.map_err(|e| e.to_string())?;
                match serde_json::from_str(&payload) {
                    Ok(op) => jobs.push((key, op)),
                    Err(e) => log::warn!("Invalid queued MOVE: {}", e),
                }
            }
            Ok(jobs)
        })();
        if let Ok(jobs) = jobs {
            for (key, op) in jobs {
                let Ok(Some(password)) = load_password(op.login.clone()) else {
                    continue;
                };
                // Claim durably before any network call. Interrupted claims require reconciliation.
                let claimed = (|| -> Result<bool, String> {
                    let db = open_cache(&cache_path(&app)?)?;
                    db.execute("UPDATE settings SET key=replace(key,'move-queue:','move-running:') WHERE key=?1",[&key]).map(|n|n==1).map_err(|e|e.to_string())
                })();
                if matches!(claimed, Ok(true)) {
                    let result = match tokio::time::timeout(
                        Duration::from_secs(60),
                        move_mail(
                            op.host,
                            op.port,
                            op.login,
                            password,
                            op.folder,
                            op.uid,
                            op.validity,
                            op.target,
                            app.clone(),
                        ),
                    )
                    .await
                    {
                        Ok(result) => result,
                        Err(_) => Err("MOVE timed out; reconciliation required".into()),
                    };
                    let running = key.replacen("move-queue:", "move-running:", 1);
                    if let Ok(db) = cache_path(&app).and_then(|p| open_cache(&p)) {
                        if result.is_ok() {
                            let _ = db.execute("DELETE FROM settings WHERE key=?1", [&running]);
                        } else {
                            let _=db.execute("UPDATE settings SET key=replace(key,'move-running:','move-review:') WHERE key=?1",[&running]);
                        }
                    }
                    if let Err(e) = result {
                        log::warn!("Queued MOVE requires review: {}", e);
                    }
                }
            }
        }
        let cleaned = (|| -> Result<usize, String> {
            let mut db = open_cache(&cache_path(&app)?)?;
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            let n=tx.execute("DELETE FROM settings WHERE key IN (SELECT 'local-move:' || substr(s.key,16) FROM settings s WHERE s.key LIKE 'move-confirmed:%' AND EXISTS (SELECT 1 FROM mail_locations l JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid WHERE l.account=json_extract(s.payload,'$.account') AND l.folder=json_extract(s.payload,'$.target') AND l.message_id=json_extract(s.payload,'$.message_id')))",[]).map_err(|e|e.to_string())?;
            tx.execute("DELETE FROM settings WHERE key LIKE 'move-confirmed:%' AND NOT EXISTS (SELECT 1 FROM settings p WHERE p.key='local-move:' || substr(settings.key,16))",[]).map_err(|e|e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(n)
        })();
        if matches!(cleaned,Ok(n) if n>0) {
            let _ = app.emit("local-mail-moves-changed", ());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[tauri::command(async)]
fn stage_mail_move(
    key: String,
    payload: String,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute(
        "INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,?2)",
        params![format!("local-move:{}", key), payload],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
// Read-only recovery inventory. Dispatching operations are deliberately not replayed.
#[tauri::command(async)]
fn mail_move_recovery_status(
    app_handle: tauri::AppHandle,
) -> Result<Vec<serde_json::Value>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT key,payload FROM settings WHERE key LIKE 'move-dispatch:%' OR key LIKE 'local-move:%' OR key LIKE 'move-queue:%' OR key LIKE 'move-running:%' OR key LIKE 'move-review:%' ORDER BY key").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    rows.map(|r| {
        let (key, payload) = r.map_err(|e| e.to_string())?;
        let value: serde_json::Value = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
        Ok(serde_json::json!({"key":key,"operation":value}))
    })
    .collect()
}

#[tauri::command(async)]
fn local_mail_moves(app_handle: tauri::AppHandle) -> Result<Vec<serde_json::Value>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut stmt = db
        .prepare("SELECT payload FROM settings WHERE key LIKE 'local-move:%'")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.map(|r| serde_json::from_str(&r.map_err(|e| e.to_string())?).map_err(|e| e.to_string()))
        .collect()
}
#[tauri::command(async)]
fn clear_local_mail_move(key: String, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute(
        "DELETE FROM settings WHERE key=?1",
        [format!("local-move:{}", key)],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn move_mail(
    host: String,
    port: u16,
    login: String,
    password: String,
    folder: String,
    uid: u32,
    validity: u32,
    target: String,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    if target.eq_ignore_ascii_case(&folder) {
        return Ok(());
    }
    let tcp = tokio::time::timeout(
        Duration::from_secs(30),
        TcpStream::connect((host.as_str(), port)),
    )
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(|e| e.to_string())?;
    let mut session = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|(e, _)| e.to_string())?;
    let mut source_junk = false;
    let mut target_junk = false;
    {
        let mut names = session
            .list(Some(""), Some("*"))
            .await
            .map_err(|e| e.to_string())?;
        let mut allowed = false;
        while let Some(name) = names.try_next().await.map_err(|e| e.to_string())? {
            let junk = name
                .attributes()
                .iter()
                .any(|a| format!("{:?}", a).to_lowercase().contains("junk"));
            if name.name() == folder {
                source_junk = junk;
            }
            if name.name() == target {
                target_junk = junk;
            }
            if name.name() == target
                && !name.attributes().iter().any(|a| {
                    let s = format!("{:?}", a).to_lowercase();
                    s.contains("trash") || s.contains("noselect")
                })
            {
                allowed = true;
            }
        }
        if !allowed {
            return Err("Destination unavailable or protected".into());
        }
    }
    let lower = target.to_lowercase();
    if [
        "trash",
        "deleted",
        "deleted items",
        "корзина",
        "удаленные",
        "удалённые",
    ]
    .iter()
    .any(|s| lower.split(['/', '.']).any(|p| p == *s))
    {
        return Err("Server trash is protected".into());
    }
    let mailbox = session.select(&folder).await.map_err(|e| e.to_string())?;
    if mailbox.uid_validity != Some(validity) {
        return Err("UIDVALIDITY changed".into());
    }
    // Never emulate MOVE with COPY + STORE Deleted + EXPUNGE.
    let capabilities = session.capabilities().await.map_err(|e| e.to_string())?;
    if !capabilities.has_str("MOVE") {
        return Err("Server does not support native MOVE; no changes made".into());
    }
    let account = serde_json::json!([host, port, login]).to_string();
    // Persist intent before the network operation. On uncertain failure retain it for reconciliation.
    {
        let db = open_cache(&cache_path(&app_handle)?)?;
        db.execute("INSERT OR REPLACE INTO pending_mail_moves(account,source_folder,source_validity,source_uid,target_folder,message_id) SELECT account,folder,validity,uid,?5,message_id FROM mail_locations WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,folder,validity,uid,target]).map_err(|e|e.to_string())?;
    }
    if source_junk != target_junk {
        // Keywords are optional on IMAP servers; never replace other flags.
        let (remove, add) = if target_junk {
            ("-FLAGS.SILENT ($NotJunk)", "+FLAGS.SILENT ($Junk)")
        } else {
            ("-FLAGS.SILENT ($Junk)", "+FLAGS.SILENT ($NotJunk)")
        };
        for command in [remove, add] {
            if let Ok(mut results) = session.uid_store(uid.to_string(), command).await {
                while let Ok(Some(_)) = results.try_next().await {}
            }
        }
    }
    // Record the dispatch boundary before MOVE. A crash or transport failure after
    // this point must be reconciled, never blindly retried.
    let operation_key = format!(
        "move-dispatch:{}",
        serde_json::json!([account, folder, validity, uid])
    );
    {
        let db = open_cache(&cache_path(&app_handle)?)?;
        let inserted = db
            .execute(
                "INSERT OR IGNORE INTO settings(key,payload) VALUES(?1,?2)",
                params![
                    operation_key,
                    serde_json::json!({"state":"dispatching","target":target}).to_string()
                ],
            )
            .map_err(|e| e.to_string())?;
        if inserted == 0 {
            return Err("Previous MOVE requires reconciliation; automatic retry blocked".into());
        }
    }
    session
        .uid_mv(uid.to_string(), &target)
        .await
        .map_err(|e| format!("MOVE outcome uncertain; reconciliation required: {}", e))?;
    {
        let db = open_cache(&cache_path(&app_handle)?)?;
        db.execute(
            "UPDATE settings SET payload=?2 WHERE key=?1",
            params![
                operation_key,
                serde_json::json!({"state":"accepted","target":target}).to_string()
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    let _ = session.logout().await;
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM mail_locations WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
        params![account, folder, validity, uid],
    )
    .map_err(|e| e.to_string())?;
    for table in [
        "headers",
        "bodies",
        "raw_messages",
        "remote_message_structure",
        "remote_mime_parts",
    ] {
        tx.execute(
            &format!(
                "DELETE FROM {table} WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4"
            ),
            params![account, folder, validity, uid],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute("INSERT OR REPLACE INTO settings(key,payload) SELECT ?1,json_object('account',?2,'target',?3,'message_id',message_id) FROM pending_mail_moves WHERE account=?2 AND source_folder=?4 AND source_validity=?5 AND source_uid=?6",params![format!("move-confirmed:{}",serde_json::json!([login,folder,validity,uid])),account,target,folder,validity,uid]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod persistent_processing_tests {
    use super::*;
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
                "SELECT content FROM attachments WHERE message_id=?1",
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
                ("storage_migrations", 16),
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
                16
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
        assert_eq!(db.total_changes() - changes, 1);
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
        assert_eq!(count("storage_migrations"), 16);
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
            .query_row("SELECT content FROM attachments", [], |r| r.get(0))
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
fn crm_enrich(app_handle: tauri::AppHandle) -> Result<usize, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    enrich_clients(&db)
}
fn enrich_clients(db: &Connection) -> Result<usize, String> {
    let token: String = db
        .query_row(
            "SELECT payload FROM settings WHERE key='dadata-token'",
            [],
            |r| r.get(0),
        )
        .map_err(|_| "Укажите ключ DaData в настройках".to_string())?;
    if token.trim().is_empty() {
        return Err("Укажите ключ DaData".into());
    }
    let mut stmt=db.prepare("SELECT inn FROM organizations WHERE name IS NULL AND NOT EXISTS(SELECT 1 FROM settings s WHERE s.key='dadata-attempt:'||organizations.inn AND CAST(s.payload AS INTEGER)>unixepoch()-86400) AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=organizations.id) LIMIT 30").map_err(|e|e.to_string())?;
    let inns = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    drop(stmt);
    let mut count = 0;
    for inn in inns {
        let body = serde_json::json!({"query":inn,"count":1}).to_string();
        if !token.trim().chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("Некорректный ключ DaData".into());
        }
        let mut child = std::process::Command::new("/usr/bin/curl")
            .args([
                "--silent",
                "--show-error",
                "--fail",
                "--max-time",
                "15",
                "--config",
                "-",
                "--data",
                &body,
                "https://suggestions.dadata.ru/suggestions/api/4_1/rs/findById/party",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        {
            use std::io::Write;
            let mut input = child.stdin.take().ok_or("DaData input unavailable")?;
            write!(input,"header = \"Content-Type: application/json\"\nheader = \"Authorization: Token {}\"\n",token.trim()).map_err(|e|e.to_string())?;
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err("Ошибка запроса DaData".into());
        }
        let v: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        let d = &v["suggestions"][0]["data"];
        if d["inn"].as_str() != Some(inn.as_str()) {
            db.execute(
                "INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,CAST(unixepoch() AS TEXT))",
                [format!("dadata-attempt:{}", inn)],
            )
            .map_err(|e| e.to_string())?;
            continue;
        }
        db.execute(
            "UPDATE organizations SET name=?2,ogrn=?3,address=?4 WHERE inn=?1",
            params![
                inn,
                d["name"]["short_with_opf"]
                    .as_str()
                    .or(v["suggestions"][0]["value"].as_str()),
                d["ogrn"].as_str(),
                d["address"]["value"].as_str()
            ],
        )
        .map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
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
    let row:Option<(String,String)>=db.query_row("SELECT h.payload,h.account FROM invoices i JOIN invoice_revisions r ON r.invoice_id=i.id JOIN organizations o ON o.id=r.buyer_id JOIN invoice_sources s ON s.revision_id=r.id JOIN mail_locations l ON l.message_id=s.message_id JOIN headers h USING(account,folder,validity,uid) WHERE o.inn=?1 AND i.number=?2 AND h.account IN (SELECT value FROM json_each(?3)) AND NOT EXISTS(SELECT 1 FROM missing_mail_locations m WHERE m.account=h.account AND m.folder=h.folder AND m.validity=h.validity AND m.uid=h.uid) ORDER BY h.date_utc DESC LIMIT 1",params![inn,number,keys_json],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|e|e.to_string())?;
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
