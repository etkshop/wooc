//! Conservative, auditable INN candidate detection from retained MIME text.
//! Candidates are NOT client confirmations.
use super::inn::find_labeled_inns;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

const KIND: &str = "inn-identification";
const VERSION: i64 = 1;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

fn collect_text(part: &mailparse::ParsedMail<'_>, output: &mut Vec<String>) {
    if !part.subparts.is_empty() {
        for child in &part.subparts { collect_text(child, output); }
        return;
    }
    let kind = part.ctype.mimetype.to_ascii_lowercase();
    // Do not decode attachments as text, nor use HTML tags or quoted markup.
    if kind != "text/plain" || part.get_content_disposition().disposition == mailparse::DispositionType::Attachment {
        return;
    }
    if let Ok(body) = part.get_body() {
        if body.len() <= MAX_TEXT_BYTES { output.push(body); }
    }
}

fn candidates(raw: &[u8]) -> Result<Vec<(String, String)>, String> {
    let parsed = mailparse::parse_mail(raw).map_err(|e| e.to_string())?;
    let mut parts = Vec::new();
    collect_text(&parsed, &mut parts);
    let mut found = std::collections::BTreeMap::new();
    for body in parts {
        // Preserve the actual text excerpt without fusing unrelated MIME parts.
        for segment in super::split_mail_text(&body) {
            if segment.kind == "quote" { continue; }
            for inn in find_labeled_inns(&segment.text) {
                let excerpt=segment.text.lines().find(|line|line.contains(&inn)).unwrap_or(&segment.text);
                found.entry(inn).or_insert_with(|| excerpt.chars().take(500).collect::<String>());
            }
        }
    }
    Ok(found.into_iter().collect())
}

pub(super) fn process(db: &mut Connection, id: &str) -> Result<(), String> {
    let state: Option<String> = db.query_row(
        "SELECT status FROM processing_jobs WHERE message_id=?1 AND kind=?2 AND version=?3",
        params![id, KIND, VERSION], |r| r.get(0)
    ).optional().map_err(|e| e.to_string())?;
    if state.as_deref() != Some("pending") && state.as_deref() != Some("failed") { return Ok(()); }

    // Parsing the immutable original and extracting INNs is CPU work, not a
    // write. Keep it outside the writer transaction.
    let raw: Vec<u8> = db.query_row(
        "SELECT raw FROM mail_messages WHERE id=?1", [id], |r| r.get(0)
    ).map_err(|e| e.to_string())?;
    let hits = candidates(&raw)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let state: Option<String> = tx.query_row(
        "SELECT status FROM processing_jobs WHERE message_id=?1 AND kind=?2 AND version=?3",
        params![id, KIND, VERSION], |r| r.get(0)
    ).optional().map_err(|e| e.to_string())?;
    if state.as_deref() != Some("pending") && state.as_deref() != Some("failed") { return Ok(()); }
    for (inn, excerpt) in hits {
        // In-house organizations must never become client candidates.
        let own: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM own_organizations o JOIN organizations org ON org.id=o.organization_id WHERE org.inn=?1)",
            [&inn], |r| r.get(0)
        ).map_err(|e| e.to_string())?;
        if own { continue; }
        // No duplicates on retries, even if an earlier run partially succeeded.
        tx.execute(
            "INSERT INTO organization_identification(message_id,inn,role,excerpt,status)
             SELECT ?1,?2,'email-body',?3,'pending'
             WHERE NOT EXISTS(SELECT 1 FROM organization_identification
                 WHERE message_id=?1 AND inn=?2 AND role='email-body' AND extraction_id IS NULL)",
            params![id,inn,excerpt]
        ).map_err(|e| e.to_string())?;
    }
    tx.execute(
        "UPDATE processing_jobs SET status='completed',attempts=attempts+1,error=NULL WHERE message_id=?1 AND kind=?2 AND version=?3",
        params![id,KIND,VERSION]
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

pub(super) fn process_selected(db: &mut Connection) -> Result<(), String> {
    // Only opt-in process folders. Never read or promote store/index-only content.
    let ids = {
        let mut stmt = db.prepare(
            "SELECT DISTINCT j.message_id FROM processing_jobs j
             JOIN mail_locations l ON l.message_id=j.message_id
             JOIN settings s ON s.key='processing-folders'
             JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account
               AND json_extract(f.value,'$.folder')=l.folder
             WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process'
               AND j.kind=?1 AND j.version=?2
               AND (j.status='pending' OR (j.status='failed' AND j.attempts<3))
               AND EXISTS(SELECT 1 FROM processing_jobs mime
                 WHERE mime.message_id=j.message_id AND mime.kind='mime' AND mime.version=1 AND mime.status='completed')
             ORDER BY (SELECT coalesce(max(lm.date_utc),0) FROM mail_locations ml JOIN local_mail lm USING(account,folder,validity,uid) WHERE ml.message_id=j.message_id) DESC,j.message_id LIMIT 2"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![KIND, VERSION], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    for id in ids {
        if super::mail_sync::background_yield() { break; }
        if let Err(error) = process(db, &id) {
            db.execute(
                "UPDATE processing_jobs SET status='failed',attempts=attempts+1,error=?4
                 WHERE message_id=?1 AND kind=?2 AND version=?3 AND status!='completed'",
                params![id,KIND,VERSION,error]
            ).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_only_plain_text_mime_parts() {
        let raw = b"MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nINN 7707083893\r\n--x\r\nContent-Type: text/html\r\n\r\n<div>500100732259</div>\r\n--x\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=test.txt\r\n\r\n500100732259\r\n--x--\r\n";
        assert_eq!(candidates(raw).unwrap().iter().map(|(inn,_)|inn.as_str()).collect::<Vec<_>>(), vec!["7707083893"]);
    }
    #[test]
    fn does_not_combine_numbers_on_separate_lines() {
        let raw = b"Content-Type: text/plain\r\n\r\n770708\r\n3893\r\n";
        assert!(candidates(raw).unwrap().is_empty());
    }
}


#[cfg(test)]
mod persistence_tests {
    use super::*;
    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE mail_messages(id TEXT PRIMARY KEY, raw BLOB NOT NULL);
             CREATE TABLE mail_locations(message_id TEXT NOT NULL, account TEXT NOT NULL, folder TEXT NOT NULL, validity INTEGER NOT NULL DEFAULT 1, uid INTEGER NOT NULL DEFAULT 1);
             CREATE TABLE settings(key TEXT PRIMARY KEY, payload TEXT NOT NULL);
             CREATE TABLE processing_jobs(message_id TEXT NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL, status TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, error TEXT, UNIQUE(message_id,kind,version));
             CREATE TABLE local_mail(account TEXT,folder TEXT,validity INTEGER,uid INTEGER,date_utc INTEGER);
             CREATE TABLE organizations(id INTEGER PRIMARY KEY, inn TEXT UNIQUE NOT NULL);
             CREATE TABLE own_organizations(organization_id INTEGER PRIMARY KEY REFERENCES organizations(id));
             CREATE TABLE organization_identification(id INTEGER PRIMARY KEY, message_id TEXT NOT NULL, extraction_id INTEGER, inn TEXT NOT NULL, role TEXT, excerpt TEXT, status TEXT NOT NULL DEFAULT 'pending');"
        ).unwrap();
        db.execute("INSERT INTO mail_messages VALUES('m1',?1)", [b"Content-Type: text/plain\r\n\r\nCustomer INN 7707083893\r\nOur INN 500100732259\r\n".as_slice()]).unwrap();
        db.execute_batch(
            "INSERT INTO mail_locations(message_id,account,folder) VALUES('m1','account','INBOX');
             INSERT INTO processing_jobs VALUES('m1','mime',1,'completed',1,NULL);
             INSERT INTO processing_jobs VALUES('m1','inn-identification',1,'pending',0,NULL);
             INSERT INTO organizations(id,inn) VALUES(1,'500100732259');
             INSERT INTO own_organizations VALUES(1);"
        ).unwrap();
        db
    }
    #[test]
    fn only_opted_in_messages_are_processed_and_own_inn_is_ignored() {
        let mut db = db();
        db.execute("INSERT INTO settings VALUES('processing-folders',?1)", [r#"[{"account":"account","folder":"INBOX","mode":"store"}]"#]).unwrap();
        process_selected(&mut db).unwrap();
        let count = |db: &Connection| db.query_row("SELECT count(*) FROM organization_identification", [], |r| r.get::<_,i64>(0)).unwrap();
        assert_eq!(count(&db),0);
        db.execute("UPDATE settings SET payload=?1 WHERE key='processing-folders'", [r#"[{"account":"account","folder":"INBOX","mode":"process"}]"#]).unwrap();
        process_selected(&mut db).unwrap();
        process_selected(&mut db).unwrap();
        assert_eq!(count(&db),1);
        assert_eq!(db.query_row("SELECT inn FROM organization_identification",[],|r|r.get::<_,String>(0)).unwrap(),"7707083893");
        assert_eq!(db.query_row("SELECT status FROM organization_identification",[],|r|r.get::<_,String>(0)).unwrap(),"pending");
        assert_eq!(db.query_row("SELECT attempts FROM processing_jobs WHERE kind='inn-identification'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    }
}

 
// Resolve client contacts after MIME and document extraction, including older messages.
pub(super) fn resolve_clients(db:&Connection)->Result<Vec<String>,String>{
    // Cache even negative/ambiguous results. Extraction triggers invalidate the
    // marker when new evidence arrives; explicit foreground requests bypass it.
    if super::mail_sync::background_yield() {return Ok(Vec::new());}
    let mut changed=Vec::new();
    let mut stmt=db.prepare("SELECT m.id FROM mail_messages m WHERE NOT EXISTS(SELECT 1 FROM client_resolution_checked c WHERE c.message_id=m.id AND c.checked_at>0) AND EXISTS(SELECT 1 FROM processing_jobs j WHERE j.message_id=m.id AND j.kind='mime' AND j.status='completed') AND NOT EXISTS(SELECT 1 FROM crm_verified_message_links om WHERE om.message_id=m.id) AND EXISTS(SELECT 1 FROM mail_locations l JOIN settings s ON s.key='processing-folders' JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder WHERE l.message_id=m.id AND coalesce(json_extract(f.value,'$.mode'),'process')='process') ORDER BY m.rowid DESC LIMIT 3").map_err(|e|e.to_string())?;
    let ids=stmt.query_map([],|r|r.get::<_,String>(0)).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    drop(stmt);
    for id in ids {
        if super::mail_sync::background_yield() {break;}
        // Mark before resolving: a concurrent new extraction can safely
        // invalidate the marker even if it arrives during this attempt.
        db.execute("INSERT OR REPLACE INTO client_resolution_checked(message_id,checked_at) VALUES(?1,0)",[&id]).map_err(|e|e.to_string())?;
        match resolve_for_message(db,Some(&id)) {
            Ok(addresses)=>{
                db.execute("UPDATE client_resolution_checked SET checked_at=unixepoch() WHERE message_id=?1 AND checked_at=0",[&id]).map_err(|e|e.to_string())?;
                changed.extend(addresses);
            },
            Err(error)=>{
                db.execute("DELETE FROM client_resolution_checked WHERE message_id=?1",[&id]).map_err(|e|e.to_string())?;
                return Err(error);
            }
        }
    }
    Ok(changed)
}

pub(super) fn resolve_for_message(db:&Connection, message_id: Option<&str>)->Result<Vec<String>,String>{
    if message_id.is_none(){return resolve_clients(db);}
    use mailparse::MailHeaderMap;
    let mut changed = Vec::new();
    let mut stmt=db.prepare("SELECT m.id,m.account,m.raw FROM mail_messages m WHERE m.id=?1 AND EXISTS(SELECT 1 FROM mail_locations l JOIN settings s ON s.key='processing-folders' JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder WHERE l.message_id=m.id AND coalesce(json_extract(f.value,'$.mode'),'process')='process') AND NOT EXISTS(SELECT 1 FROM crm_verified_message_links om WHERE om.message_id=m.id) AND EXISTS(SELECT 1 FROM processing_jobs j WHERE j.message_id=m.id AND j.kind='mime' AND j.status='completed')").map_err(|e|e.to_string())?;
    let rows=stmt.query_map([message_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Vec<u8>>(2)?))).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    drop(stmt);
    for (id,account,raw) in rows {
        let Ok(mail)=mailparse::parse_mail(&raw) else {continue};
        let addresses=super::parse_participant_addresses(&mail.headers.get_first_value("From").unwrap_or_default());
        let account_login=serde_json::from_str::<serde_json::Value>(&account).ok().and_then(|v|v.get(2).and_then(|x|x.as_str()).map(str::to_owned)).unwrap_or(account.clone());
        if addresses.len()!=1 || addresses[0].eq_ignore_ascii_case(&account_login){continue;}
        let Some(email)=super::crm::normalize_email(&addresses[0]) else {continue};
        let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
        let mut known=tx.prepare("SELECT DISTINCT o.id FROM organizations o JOIN crm_verified_contact_links oc ON oc.organization_id=o.id JOIN contacts c ON c.id=oc.contact_id WHERE (lower(trim(c.email))=?1 OR EXISTS(SELECT 1 FROM crm_contact_emails ce WHERE ce.contact_id=c.id AND ce.normalized=?1)) AND c.archived_at IS NULL AND c.merged_into_id IS NULL AND o.archived_at IS NULL AND o.merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=o.id) AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id)").map_err(|e|e.to_string())?;
        let ids=known.query_map([&email],|r|r.get::<_,i64>(0)).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
        drop(known);
        let org=if ids.len()<=1 {
            // Do not bind a sender from only the first of several unfinished documents.
            let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE a.message_id=?1 AND (lower(a.filename) LIKE '%.doc' OR lower(a.filename) LIKE '%.docx' OR lower(a.filename) LIKE '%.pdf' OR lower(a.filename) LIKE '%.xls' OR lower(a.filename) LIKE '%.xlsx') AND NOT EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.status IN ('completed','failed')))",[&id],|r|r.get(0)).map_err(|e|e.to_string())?;
            if pending {continue;}
            let mut hits=std::collections::BTreeSet::new();
            for (inn,_) in candidates(&raw)? {hits.insert(inn);}
            let mut docs=tx.prepare("SELECT b.text FROM document_blocks b JOIN document_extractions e ON e.id=b.extraction_id JOIN documents d ON d.id=e.document_id JOIN attachments a ON a.id=d.attachment_id WHERE a.message_id=?1 AND e.status='completed' AND b.kind IN ('page','paragraph') UNION ALL SELECT coalesce(c.raw_text,'')||' | '||coalesce(next.raw_text,'') FROM document_cells c JOIN document_tables t ON t.id=c.table_id JOIN document_extractions e ON e.id=t.extraction_id JOIN documents d ON d.id=e.document_id JOIN attachments a ON a.id=d.attachment_id LEFT JOIN document_cells next ON next.table_id=c.table_id AND next.row_index=c.row_index AND next.column_index=c.column_index+1 WHERE a.message_id=?1 AND e.status='completed' UNION ALL SELECT p.text FROM ocr_pages p JOIN ocr_runs r ON r.id=p.run_id JOIN documents d ON d.id=r.document_id JOIN attachments a ON a.id=d.attachment_id WHERE a.message_id=?1 AND r.status='completed' AND p.status<>'rejected'").map_err(|e|e.to_string())?;
            let texts=docs.query_map([&id],|r|r.get::<_,Option<String>>(0)).map_err(|e|e.to_string())?;
            for t in texts {if let Some(t)=t.map_err(|e|e.to_string())? {hits.extend(find_labeled_inns(&t));}}
            let mut filtered=Vec::new();
            for inn in hits {let own:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM own_organizations x JOIN organizations o ON o.id=x.organization_id WHERE o.inn=?1)",[&inn],|r|r.get(0)).map_err(|e|e.to_string())?;if !own {filtered.push(inn);}}
            if filtered.len()>1 {continue;}
            if filtered.is_empty() {continue;}
            let inn=&filtered[0];
            if let Some(existing)=ids.first() {
                let same:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND inn=?2)",params![existing,inn],|r|r.get(0)).map_err(|e|e.to_string())?;
                if !same {continue;}
            }
            tx.execute("INSERT OR IGNORE INTO organizations(inn,source) VALUES(?1,'extraction')",[inn]).map_err(|e|e.to_string())?;
            let org=tx.query_row("SELECT id FROM organizations WHERE inn=?1 AND archived_at IS NULL AND merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=organizations.id)",[inn],|r|r.get::<_,i64>(0)).optional().map_err(|e|e.to_string())?;
            let Some(org)=org else {continue}; org
        }else{continue;};
        let contact:Option<i64>=tx.query_row("SELECT c.id FROM contacts c WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL AND (lower(trim(c.email))=?1 OR EXISTS(SELECT 1 FROM crm_contact_emails ce WHERE ce.contact_id=c.id AND ce.normalized=?1)) ORDER BY c.id LIMIT 1",[&email],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        let contact=match contact { Some(id)=>id, None=>{tx.execute("INSERT OR IGNORE INTO contacts(email) VALUES(?1)",[&email]).map_err(|e|e.to_string())?; let Some(id)=tx.query_row("SELECT id FROM contacts WHERE email=?1 AND archived_at IS NULL AND merged_into_id IS NULL",[&email],|r|r.get::<_,i64>(0)).optional().map_err(|e|e.to_string())? else {continue}; id} };
        let excluded:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM crm_contact_org_exclusions WHERE contact_id=?1 AND organization_id=?2)",params![contact,org],|r|r.get(0)).map_err(|e|e.to_string())?;
        if excluded {continue;}
        // Explicit labeled INN evidence can restore a quarantined link. An old
        // contact association by itself is never used as evidence.
        tx.execute("DELETE FROM crm_contact_org_quarantine WHERE contact_id=?1 AND organization_id=?2",params![contact,org]).map_err(|e|e.to_string())?;
        tx.execute("DELETE FROM crm_message_org_quarantine WHERE message_id=?1 AND organization_id=?2",params![&id,org]).map_err(|e|e.to_string())?;
        tx.execute("DELETE FROM crm_mail_org_quarantine WHERE organization_id=?1 AND local_id IN (SELECT lm.id FROM local_mail lm JOIN mail_locations l USING(account,folder,validity,uid) WHERE l.message_id=?2)",params![org,&id]).map_err(|e|e.to_string())?;
        tx.execute("INSERT OR IGNORE INTO organization_contacts VALUES(?1,?2)",params![org,contact]).map_err(|e|e.to_string())?;
        tx.execute("INSERT OR IGNORE INTO organization_messages VALUES(?1,?2)",params![org,id]).map_err(|e|e.to_string())?;
        tx.execute("INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) SELECT lm.id,?1,'document' FROM local_mail lm JOIN mail_locations l USING(account,folder,validity,uid) WHERE l.message_id=?2",params![org,id]).map_err(|e|e.to_string())?;
        tx.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) SELECT lm.id FROM local_mail lm JOIN mail_locations l USING(account,folder,validity,uid) WHERE l.message_id=?1",[&id]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e|e.to_string())?;
        changed.push(email);
    }
    Ok(changed)
}


#[cfg(test)]
#[test]
fn selected_legacy_card_creates_crm_link_once_without_processing_archive() {
    let mut db=super::open_cache(std::path::Path::new(":memory:")).unwrap();
    let account="owner@example.test";
    db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)",
        [serde_json::json!([{"account":account,"folder":"INBOX","mode":"process"}]).to_string()]).unwrap();
    for (id,uid) in [("older",1),("selected",2)] {
        let raw=format!("From: client{uid}@example.test\r\nTo: owner@example.test\r\nSubject: Request\r\n\r\nPlease send a quote.");
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)",params![id,account,raw.as_bytes()]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',1,?2,?3)",params![account,uid,id]).unwrap();
        db.execute("INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES(?1,'INBOX',1,?2,'INBOX',1,?2)",params![account,uid]).unwrap();
        db.execute("INSERT INTO processing_jobs(message_id,kind,version,status) VALUES(?1,'mime',1,'completed')", [id]).unwrap();
        db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES(?1,'1','Реквизиты.doc','application/msword',?2)",params![id,super::docx_extraction::legacy_doc_fixture()]).unwrap();
    }
    // Simulate the legacy error: an actual phone happened to pass the INN checksum.
    db.execute("INSERT INTO organizations(inn,name,source) VALUES('9511106839','Ошибочная карточка','extraction')",[]).unwrap();
    let bad=db.last_insert_rowid();
    db.execute("INSERT INTO crm_organization_phones(organization_id,phone,normalized,source) VALUES(?1,'+7 951 110 68 39','79511106839','extraction')",[bad]).unwrap();
    db.execute("INSERT INTO contacts(email) VALUES('client2@example.test')",[]).unwrap();
    let contact=db.last_insert_rowid();
    db.execute("INSERT INTO organization_contacts VALUES(?1,?2)",params![bad,contact]).unwrap();
    db.execute("INSERT INTO organization_messages VALUES(?1,'selected')",[bad]).unwrap();
    let card=super::crm::entities::contact_card(&db,"client2@example.test").unwrap();
    assert!(card.organizations.is_empty());
    assert_eq!(card.suspect_organizations.len(),1);
    assert!(resolve_for_message(&db,Some("selected")).unwrap().is_empty());
    db.execute("INSERT INTO client_resolution_checked(message_id,checked_at) VALUES('selected',unixepoch())",[]).unwrap();
    super::document_extraction::process_for_message(&mut db,Some("selected")).unwrap();
    let checked:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM client_resolution_checked WHERE message_id='selected')",[],|r|r.get(0)).unwrap();
    assert!(!checked, "new document evidence must invalidate a previous negative check");
    assert_eq!(resolve_for_message(&db,Some("selected")).unwrap(),vec!["client2@example.test".to_string()]);
    assert!(resolve_for_message(&db,Some("selected")).unwrap().is_empty());
    let count=|sql:&str|db.query_row(sql,[],|r|r.get::<_,i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM organizations WHERE inn='7707083893'"),1);
    assert_eq!(count("SELECT count(*) FROM organization_contacts"),2); // preserve the old link for manual review
    assert_eq!(count("SELECT count(*) FROM organization_messages WHERE message_id='selected'"),2);
    assert_eq!(count("SELECT count(*) FROM crm_local_organizations"),1);
    assert_eq!(count("SELECT count(*) FROM document_extractions"),1);
    let card=super::crm::entities::contact_card(&db,"client2@example.test").unwrap();
    assert_eq!(card.organizations.len(),1);
    assert_eq!(card.organizations[0].inn,"7707083893");
    assert_eq!(card.suspect_organizations.len(),1);
}
