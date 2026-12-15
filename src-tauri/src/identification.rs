//! Conservative, auditable INN candidate detection from retained MIME text.
//! Candidates are NOT client confirmations.
use super::inn::find_inns;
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
        for line in body.lines() {
            if line.len() > MAX_TEXT_BYTES { continue; }
            for inn in find_inns(line) {
                found.entry(inn).or_insert_with(|| line.chars().take(500).collect::<String>());
            }
        }
    }
    Ok(found.into_iter().collect())
}

pub(super) fn process(db: &mut Connection, id: &str) -> Result<(), String> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let state: Option<String> = tx.query_row(
        "SELECT status FROM processing_jobs WHERE message_id=?1 AND kind=?2 AND version=?3",
        params![id, KIND, VERSION], |r| r.get(0)
    ).optional().map_err(|e| e.to_string())?;
    if state.as_deref() == Some("completed") { return Ok(()); }
    if state.as_deref() != Some("pending") && state.as_deref() != Some("failed") { return Ok(()); }

    let raw: Vec<u8> = tx.query_row(
        "SELECT raw FROM mail_messages WHERE id=?1", [id], |r| r.get(0)
    ).map_err(|e| e.to_string())?;
    let hits = candidates(&raw)?;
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
             ORDER BY j.message_id LIMIT 20"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![KIND, VERSION], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    for id in ids {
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
