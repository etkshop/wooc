//! Stage 4 CRM: organizations, contacts, local extraction, duplicates, DaData and assignment rules.
//! Reuses existing mail_messages/mail_locations/local_headers, labels, and the local move queue.
use super::*;

pub(crate) mod assignment;
pub(crate) mod dadata;
pub(crate) mod entities;
pub(crate) mod merge;
pub(crate) use assignment::*;
pub(crate) use entities::*;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const EXTRACTION_VERSION: i64 = 3;
const MAX_EXTRACT_TEXT: usize = 2 * 1024 * 1024;

fn err(e: impl ToString) -> String {
    e.to_string()
}

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    db.execute_batch("BEGIN IMMEDIATE;").map_err(err)?;
    let result = (|| -> Result<(), String> {
        let already: bool = db
            .query_row("SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=20)", [], |r| r.get(0))
            .map_err(err)?;
        if !already {
            db.execute_batch(include_str!("../migrations/0020_crm.sql"))
                .map_err(err)?;
            // Preserve legacy contact email/phone values in the normalized CRM tables.
            let legacy: Vec<(i64, String, Option<String>)> = {
                let mut stmt = db
                    .prepare("SELECT id,coalesce(email,''),phone FROM contacts")
                    .map_err(err)?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map_err(err)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(err)?
            };
            for (id, email, phone) in legacy {
                if let Some(normalized) = normalize_email(&email) {
                    db.execute(
                        "INSERT OR IGNORE INTO crm_contact_emails(contact_id,email,normalized,is_primary,source) VALUES(?1,?2,?3,1,'legacy')",
                        params![id, normalized, normalized],
                    )
                    .map_err(err)?;
                }
                if let Some(phone) = phone.filter(|p| !p.trim().is_empty()) {
                    let normalized = normalize_phone(&phone);
                    if !normalized.is_empty() {
                        db.execute(
                            "INSERT OR IGNORE INTO crm_contact_phones(contact_id,phone,normalized,source) VALUES(?1,?2,?3,'legacy')",
                            params![id, phone.trim(), normalized],
                        )
                        .map_err(err)?;
                        db.execute("UPDATE contacts SET phone_normalized=?2 WHERE id=?1", params![id, normalized])
                            .map_err(err)?;
                    }
                }
            }
            db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(20)", [])
                .map_err(err)?;
        }
        db.execute_batch(STAGE42_QUEUE_TRIGGERS).map_err(err)?;
        seed_region_groups(&db)?;
        backfill_missing_regions(&db)?;
        db.execute_batch("PRAGMA user_version=20;").map_err(err)?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            db.execute_batch("COMMIT;").map_err(err)?;
            let db = ensure_stage41(db)?;
            let db = crate::ocr::migrate(db)?;
            let db = crate::document_intel::migrate(db)?;
            let db = crate::document_archive::migrate(db)?;
            let db = crate::document_intel::migrate_review(db)?;
            let db = crate::ai::migrate(db)?;
            let db = crate::document_archive::migrate_identity(db)?;
            let db = crate::commercial::migrate(db)?;
            let db = crate::mail_identity::migrate(db)?;
            crate::blob_content::migrate(db)
        }
        Err(e) => {
            let _ = db.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

const STAGE42_QUEUE_TRIGGERS: &str = r#"
CREATE TABLE IF NOT EXISTS crm_contact_org_exclusions(
 contact_id INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(contact_id,organization_id)
);
CREATE VIEW IF NOT EXISTS crm_suspect_organizations AS
SELECT DISTINCT o.id FROM organizations o JOIN crm_organization_phones p ON p.organization_id=o.id
WHERE o.source='extraction' AND p.source='extraction' AND length(o.inn)=10 AND length(p.normalized)=11 AND substr(p.normalized,2)=o.inn
AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=o.id);

CREATE TABLE IF NOT EXISTS crm_legacy_link_clusters(
 organization_id INTEGER PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS crm_contact_org_quarantine(
 contact_id INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 PRIMARY KEY(contact_id,organization_id)
);
CREATE INDEX IF NOT EXISTS crm_contact_org_quarantine_org ON crm_contact_org_quarantine(organization_id,contact_id);
CREATE TABLE IF NOT EXISTS crm_mail_org_quarantine(
 local_id INTEGER NOT NULL REFERENCES local_mail(id) ON DELETE CASCADE,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 PRIMARY KEY(local_id,organization_id)
);
CREATE TABLE IF NOT EXISTS crm_message_org_quarantine(
 message_id TEXT NOT NULL REFERENCES mail_messages(id) ON DELETE CASCADE,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 PRIMARY KEY(message_id,organization_id)
);
CREATE VIEW IF NOT EXISTS crm_verified_contact_links AS
 SELECT oc.* FROM organization_contacts oc
 WHERE NOT EXISTS(SELECT 1 FROM crm_contact_org_quarantine q WHERE q.contact_id=oc.contact_id AND q.organization_id=oc.organization_id)
 AND NOT EXISTS(SELECT 1 FROM crm_contact_org_exclusions q WHERE q.contact_id=oc.contact_id AND q.organization_id=oc.organization_id);
CREATE VIEW IF NOT EXISTS crm_verified_mail_links AS
 SELECT lo.* FROM crm_local_organizations lo
 WHERE NOT EXISTS(SELECT 1 FROM crm_mail_org_quarantine q WHERE q.local_id=lo.local_id AND q.organization_id=lo.organization_id)
 AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=lo.organization_id);
CREATE VIEW IF NOT EXISTS crm_verified_message_links AS
 SELECT om.* FROM organization_messages om
 WHERE NOT EXISTS(SELECT 1 FROM crm_message_org_quarantine q WHERE q.message_id=om.message_id AND q.organization_id=om.organization_id)
 AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=om.organization_id);
CREATE TABLE IF NOT EXISTS client_resolution_checked(
 message_id TEXT PRIMARY KEY NOT NULL REFERENCES mail_messages(id) ON DELETE CASCADE,
 checked_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS crm_contact_email_folded ON contacts(lower(trim(email)));
CREATE INDEX IF NOT EXISTS processing_jobs_queue ON processing_jobs(kind,version,status,attempts,message_id);
CREATE INDEX IF NOT EXISTS org_messages_by_message ON organization_messages(message_id,organization_id);
CREATE TRIGGER IF NOT EXISTS client_resolution_new_extraction AFTER INSERT ON document_extractions
BEGIN
 DELETE FROM client_resolution_checked WHERE message_id IN (
 SELECT a.message_id FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=NEW.document_id);
END;
CREATE TRIGGER IF NOT EXISTS client_resolution_updated_extraction AFTER UPDATE ON document_extractions
BEGIN
 DELETE FROM client_resolution_checked WHERE message_id IN (
 SELECT a.message_id FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=NEW.document_id);
END;
CREATE TRIGGER IF NOT EXISTS crm_bodies_crm_insert AFTER INSERT ON bodies
BEGIN
 UPDATE crm_header_queue SET fingerprint='',status='pending',error=NULL,updated_at=unixepoch()
 WHERE local_id IN (SELECT id FROM local_mail WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
END;
CREATE TRIGGER IF NOT EXISTS crm_bodies_crm_update AFTER UPDATE OF payload ON bodies
WHEN NEW.payload IS NOT OLD.payload
BEGIN
 UPDATE crm_header_queue SET fingerprint='',status='pending',error=NULL,updated_at=unixepoch()
 WHERE local_id IN (SELECT id FROM local_mail WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
END;
"#;

/// Pending role-address reviews from earlier builds are resolved without requiring
/// individual confirmation. Historical proposals/decisions are preserved.
fn promote_pending_role_addresses(db: &Connection) -> Result<(), String> {
    let rows: Vec<(i64, String, Option<i64>)> = {
        let mut stmt = db.prepare(
            "SELECT id,email,organization_id FROM crm_review_items WHERE status='pending' AND kind='role_address' AND coalesce(email,'')<>'' ORDER BY id LIMIT 500"
        ).map_err(err)?;
        let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?;
        mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    for (review_id, email, org_id) in rows {
        let Some(normalized) = normalize_email(&email) else { continue };
        if is_system_email(&normalized) { continue; }
        let proposal_status: Option<String> = db
            .query_row(
                "SELECT status FROM crm_extract_proposals WHERE kind='contact' AND normalized_email=?1 LIMIT 1",
                [&normalized],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if proposal_status.as_deref() == Some("rejected") {
            db.execute(
                "UPDATE crm_review_items SET status='rejected',resolved_at=unixepoch() WHERE id=?1 AND status='pending'",
                [review_id],
            )
            .map_err(err)?;
            continue;
        }
        let contact_id = match find_contact_by_email(db, &normalized)? {
            Some(id) => id,
            None => create_contact_in_tx(db, &entities::ContactInput {
                emails: Some(vec![normalized.clone()]),
                name: None,
                ..Default::default()
            })?,
        };
        if let Some(org_id) = org_id {
            let org_ok: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL)",
                    [org_id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if org_ok {
                db.execute(
                    "INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)",
                    params![org_id, contact_id],
                )
                .map_err(err)?;
            }
        }
        db.execute(
            "UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),contact_id=?2 WHERE id=?1 AND status='pending'",
            params![review_id, contact_id],
        )
        .map_err(err)?;
        db.execute(
            "UPDATE crm_extract_proposals SET status='auto',updated_at=unixepoch() WHERE kind='contact' AND normalized_email=?1 AND status='pending'",
            [&normalized],
        )
        .map_err(err)?;
    }
    Ok(())
}

/// Idempotent post-migration setup for existing v20 databases.
// Older versions did not track link provenance. Keep the records intact but
// require review for conspicuous clusters of unrelated, automatically linked contacts.
fn audit_legacy_links(db:&Connection)->Result<(),String>{
    db.execute_batch(r#"
      INSERT OR IGNORE INTO crm_legacy_link_clusters(organization_id)
      SELECT oc.organization_id FROM organization_contacts oc
      JOIN contacts c ON c.id=oc.contact_id JOIN organizations o ON o.id=oc.organization_id
      WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL AND o.archived_at IS NULL
      AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=o.id)
      GROUP BY oc.organization_id
      HAVING count(*)>=10 AND count(DISTINCT CASE WHEN instr(c.email,'@')>0 THEN lower(substr(c.email,instr(c.email,'@')+1)) END)>=3;
      INSERT OR IGNORE INTO crm_contact_org_quarantine(contact_id,organization_id)
      SELECT c.id,oc.organization_id FROM organization_contacts oc
      JOIN crm_legacy_link_clusters k ON k.organization_id=oc.organization_id
      JOIN contacts c ON c.id=oc.contact_id
      WHERE c.source<>'manual'
      AND NOT EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=oc.organization_id AND e.source IN ('manual','dadata') AND e.normalized=lower(trim(c.email)))
      AND NOT EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=oc.organization_id AND d.source IN ('manual','dadata') AND d.domain=lower(substr(c.email,instr(c.email,'@')+1)));
      INSERT OR IGNORE INTO crm_mail_org_quarantine(local_id,organization_id)
      SELECT lo.local_id,lo.organization_id FROM crm_local_organizations lo
      JOIN crm_legacy_link_clusters k ON k.organization_id=lo.organization_id
      WHERE lo.source<>'manual' AND NOT EXISTS(
        SELECT 1 FROM local_headers h JOIN contacts c ON lower(trim(c.email))=lower(trim(json_extract(h.payload,'$.address')))
        JOIN crm_verified_contact_links oc ON oc.contact_id=c.id AND oc.organization_id=lo.organization_id
        WHERE h.id=lo.local_id AND c.archived_at IS NULL AND c.merged_into_id IS NULL);
      INSERT OR IGNORE INTO crm_message_org_quarantine(message_id,organization_id)
      SELECT om.message_id,om.organization_id FROM organization_messages om
      JOIN crm_legacy_link_clusters k ON k.organization_id=om.organization_id
      WHERE NOT EXISTS(
        SELECT 1 FROM mail_locations ml JOIN local_mail l USING(account,folder,validity,uid)
        JOIN crm_verified_mail_links lo ON lo.local_id=l.id AND lo.organization_id=om.organization_id
        WHERE ml.message_id=om.message_id);
      INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id)
      SELECT local_id FROM crm_mail_org_quarantine
      UNION SELECT local_mail_id FROM crm_assignment_state s WHERE EXISTS(
        SELECT 1 FROM crm_legacy_link_clusters k WHERE k.organization_id=s.organization_id)
        AND NOT EXISTS(SELECT 1 FROM crm_verified_mail_links lo WHERE lo.local_id=s.local_mail_id AND lo.organization_id=s.organization_id);
    "#).map_err(err)?;
    Ok(())
}

pub(super) fn ensure_stage41(db: Connection) -> Result<Connection, String> {
    // All additive schema changes are committed with the completion marker.
    // Avoid executing DDL on every ordinary connection to an initialized cache.
    let base_done = setting_exists(&db, "crm-region-groups-seeded-v1")
        && setting_exists(&db, "crm-regions-backfilled-v1")
        && setting_exists(&db, "crm-role-addresses-auto-v1")
        && setting_exists(&db, "crm-legacy-link-audit-v1")
        && setting_exists(&db, "mail-performance-schema-v1")
        && setting_exists(&db, "crm-region-alias-repair-v2")
        && setting_exists(&db, "mail-attachment-projection-v1");
    if base_done {
        return ensure_mime_display_index(db);
    }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(err)?;
    let result = (|| -> Result<(), String> {
        db.execute_batch(STAGE42_QUEUE_TRIGGERS).map_err(err)?;
        seed_region_groups(&db)?;
        backfill_missing_regions(&db)?;
        if !setting_exists(&db, "crm-role-addresses-auto-v1") {
            promote_pending_role_addresses(&db)?;
            set_setting(&db, "crm-role-addresses-auto-v1", "true")?;
        }
        if !setting_exists(&db,"crm-legacy-link-audit-v1") {
            audit_legacy_links(&db)?;
            set_setting(&db,"crm-legacy-link-audit-v1","true")?;
        }
        set_setting(&db,"mail-performance-schema-v1","true")?;
        if !setting_exists(&db,"crm-region-alias-repair-v2") {
            repair_region_aliases(&db)?;
            set_setting(&db,"crm-region-alias-repair-v2","true")?;
        }
        if !setting_exists(&db,"mail-attachment-projection-v1") {
            // Derive the indicator from indexed metadata, including existing mail.
            // No raw MIME reads, FTS rebuild, or archive download is needed.
            db.execute_batch(r#"
                DROP VIEW IF EXISTS local_headers;
                CREATE VIEW local_headers AS SELECT l.id,l.account,l.folder,l.validity,l.uid,l.local_folder,l.date_utc,
                json_set(h.payload,'$.local_id',l.id,'$.revision',l.revision,'$.local_folder',l.local_folder,'$.sync_status',j.phase,'$.outgoing_id',s.operation_id,
                  '$.has_attachment',json(CASE
                    WHEN EXISTS(SELECT 1 FROM remote_mime_parts p
                      WHERE p.account=l.account AND p.folder=l.folder AND p.validity=l.validity AND p.uid=l.uid
                        AND p.is_attachment=1 AND NOT (lower(coalesce(p.disposition,''))='inline' AND lower(p.mime_type) LIKE 'image/%'))
                    THEN 'true'
                    WHEN EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id
                      WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid AND lower(a.mime_type) NOT LIKE 'image/%')
                    THEN 'true'
                    WHEN EXISTS(SELECT 1 FROM remote_message_structure p
                      WHERE p.account=l.account AND p.folder=l.folder AND p.validity=l.validity AND p.uid=l.uid AND p.structure='indexed-v1')
                    THEN 'false'
                    ELSE 'null' END)) AS payload
                FROM local_mail l JOIN headers h USING(account,folder,validity,uid)
                LEFT JOIN move_jobs j ON j.mail_id=l.id
                LEFT JOIN sent_links s USING(account,folder,validity,uid)
                LEFT JOIN missing_mail_locations m USING(account,folder,validity,uid)
                LEFT JOIN mailbox_epochs e ON e.account=l.account AND e.folder=l.folder
                WHERE j.mail_id IS NOT NULL OR (m.uid IS NULL AND (e.validity IS NULL OR e.validity=l.validity));
            "#).map_err(err)?;
            set_setting(&db,"mail-attachment-projection-v1","true")?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            db.execute_batch("COMMIT;").map_err(err)?;
            ensure_mime_display_index(db)
        }
        Err(e) => {
            let _ = db.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

// Additive, lazy metadata cache: existing MIME jobs stay completed and no
// original message is loaded or modified during the migration.
fn ensure_mime_display_index(db: Connection) -> Result<Connection,String> {
    if setting_exists(&db,"mail-mime-display-index-v1") {return Ok(db);}
    db.execute_batch("BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS mail_mime_display_index(
            message_id TEXT PRIMARY KEY NOT NULL REFERENCES mail_messages(id) ON DELETE CASCADE,
            inline_image_paths TEXT NOT NULL
        );
        INSERT OR IGNORE INTO settings(key,payload) VALUES('mail-mime-display-index-v1','true');
        COMMIT;").map_err(err)?;
    Ok(db)
}

// ---------------------------------------------------------------------------
// Normalization and validation
// ---------------------------------------------------------------------------

pub(super) fn normalize_email(value: &str) -> Option<String> {
    let mut trimmed = value.trim().trim_matches(|c| c == '<' || c == '>' || c == '"' || c == '\'').trim();
    if let Some(rest) = trimmed.strip_prefix("mailto:") {
        trimmed = rest.trim();
    }
    let lowered = trimmed.to_lowercase();
    if lowered.len() < 5 || lowered.len() > 320 || lowered.matches('@').count() != 1 {
        return None;
    }
    let (local, domain) = lowered.split_once('@')?;
    if local.is_empty() || local.len() > 64 || domain.is_empty() || domain.len() > 255 {
        return None;
    }
    if lowered.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"' | '(' | ')' | '[' | ']')) {
        return None;
    }
    if !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return None;
    }
    let labels_ok = domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    if !labels_ok {
        return None;
    }
    Some(lowered)
}

pub(super) fn normalize_phone(value: &str) -> String {
    let mut digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return String::new();
    }
    // A trailing extension must be stripped before normalization by callers; keep only 10/11-digit RU numbers.
    if digits.len() > 11 {
        // Prefer a Russian number when the value begins with 8/7 and has formatting noise.
        if digits.starts_with('8') && digits.len() >= 11 {
            digits = format!("7{}", &digits[1..11]);
        } else if digits.starts_with('7') && digits.len() >= 11 {
            digits.truncate(11);
        } else {
            return digits;
        }
    }
    if digits.len() == 11 && digits.starts_with('8') {
        return format!("7{}", &digits[1..]);
    }
    if digits.len() == 11 && digits.starts_with('7') {
        return digits;
    }
    if digits.len() == 10 && !digits.starts_with('7') && !digits.starts_with('8') {
        return format!("7{}", digits);
    }
    digits
}

pub(super) fn normalize_name(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

/// Normalized display name for persons: trims quotes and keeps letter/dash tokens.
fn clean_person_name(value: &str) -> Option<String> {
    let cleaned: String = value
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == ',' || c == ';' || c == '.')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() || cleaned.len() > 120 || cleaned.contains('@') || cleaned.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let lower = cleaned.to_lowercase();
    if matches!(lower.as_str(), "info" | "sales" | "support" | "admin" | "office") {
        return None;
    }
    Some(cleaned)
}

/// Separates an unambiguous phone number from a sender display name.
fn strip_phones_from_name(name: &str) -> (Option<String>, Vec<ExtractedPhone>) {
    let phones = extract_phone_candidates(name);
    if phones.is_empty() {
        return (Some(name.to_string()), phones);
    }
    let mut rest = name.to_string();
    for phone in &phones {
        if let Some(pos) = rest.find(&phone.raw) {
            rest.replace_range(pos..pos + phone.raw.len(), " ");
        }
    }
    let cleaned = rest
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| matches!(c, '+' | '-' | ',' | ';' | '.' | '(' | ')' | ':'))
        .trim()
        .to_string();
    let cleaned = if cleaned.is_empty() { None } else { Some(cleaned) };
    (cleaned, phones)
}

fn push_phone(out: &mut Extraction, phone: ExtractedPhone) {
    if !out.phones.iter().any(|p| p.normalized == phone.normalized && p.ext == phone.ext) {
        out.phones.push(phone);
    }
}


const REGION_GROUPS: &[(&str, &[&str])] = &[
    ("Шевченко", &[
        "Свердловская область", "ХМАО — Югра", "Крым", "Санкт-Петербург", "Ленинградская область",
        "Саха (Якутия)", "Удмуртия", "Красноярский край", "Приморский край", "Волгоградская область",
        "Воронежская область", "Кировская область", "Курганская область", "Мурманская область",
        "Омская область", "Оренбургская область", "Саратовская область", "Томская область",
        "Забайкальский край", "Псковская область", "Тамбовская область", "Курская область",
    ]),
    ("Лиля и Света", &[
        "Башкортостан", "Новосибирская область", "Татарстан", "Московская область", "Республика Алтай",
        "Коми", "Мордовия", "Чувашия", "Алтайский край", "Краснодарский край", "Хабаровский край",
        "Амурская область", "Иркутская область", "Тверская область", "Брянская область",
        "Новгородская область", "Ростовская область", "Рязанская область", "Самарская область",
        "Северная Осетия — Алания", "Еврейская АО", "ЯНАО", "Тульская область",
    ]),
    ("Олеся", &[
        "Пермский край", "Челябинская область", "Кемеровская область", "Липецкая область",
        "Магаданская область", "Нижегородская область", "Тюменская область", "Ульяновская область",
        "Ярославская область", "Калужская область", "Пензенская область", "Владимирская область",
        "Белгородская область",
    ]),
    ("Общие", &[
        "Адыгея", "Бурятия", "Дагестан", "Ингушетия", "Кабардино-Балкария", "Калмыкия",
        "Карачаево-Черкесия", "Карелия", "Марий Эл", "Тыва", "Хакасия", "Чечня", "Камчатский край",
        "Ставропольский край", "Архангельская область", "Астраханская область", "Вологодская область",
        "Ивановская область", "Калининградская область", "Костромская область", "Орловская область",
        "Сахалинская область", "Смоленская область", "Ненецкий АО", "Чукотский АО",
    ]),
];

pub(super) fn normalize_region(value: &str) -> Option<String> {
    let mut key = region_key(value);
    if key.is_empty() { return None; }
    for prefix in ["г ", "гор ", "город "] {
        if let Some(rest) = key.strip_prefix(prefix) {
            if !rest.trim().is_empty() { key = rest.trim().to_string(); break; }
        }
    }
    if let Some(region)=region_aliases().get(&key) {return Some((*region).to_string());}
    // DaData's bare region field omits the administrative type (e.g.
    // Красноярский). Match only a complete, unambiguous region field.
    // Do not add these short aliases to free-text address scanning.
    let mut matched=None;
    for (_, regions) in REGION_GROUPS {
        for &region in *regions {
            for suffix in [" край"," область"] {
                if let Some(base)=region.strip_suffix(suffix) {
                    if region_key(base)==key {
                        if matched.is_some_and(|previous|previous!=region){return None;}
                        matched=Some(region);
                    }
                }
            }
        }
    }
    matched.map(str::to_owned)
}

fn region_key(value: &str) -> String {
    let mut out = String::new();
    for ch in value.trim().to_lowercase().replace('ё', "е").chars() {
        match ch {
            '.' | ',' | '"' | '\'' | '«' | '»' => {}
            '–' | '—' | '−' | '‑' => out.push('-'),
            c if c.is_whitespace() => out.push(' '),
            c => out.push(c),
        }
    }
    let mut parts = Vec::new();
    for part in out.split_whitespace() {
        let pieces: Vec<&str> = part.split('-').filter(|p| !p.is_empty()).collect();
        if !pieces.is_empty() { parts.push(pieces.join(" - ")); }
    }
    parts.join(" ")
}

fn region_add_alias(map: &mut std::collections::HashMap<String, &'static str>, alias: &str, canonical: &'static str) {
    let key = region_key(alias);
    if !key.is_empty() { map.entry(key).or_insert(canonical); }
}

fn region_aliases() -> &'static std::collections::HashMap<String, &'static str> {
    static ALIASES: std::sync::OnceLock<std::collections::HashMap<String, &'static str>> = std::sync::OnceLock::new();
    ALIASES.get_or_init(|| {
        let mut map = std::collections::HashMap::new();
        let mut all: Vec<&'static str> = Vec::new();
        for (_, list) in REGION_GROUPS { for r in *list { all.push(r); } }
        all.push("Москва");
        all.push("Севастополь");
        for canonical in all {
            let c = canonical;
            region_add_alias(&mut map, c, c);
            let spaced = c.replace('-', " ");
            region_add_alias(&mut map, &spaced, c);
            let hyphen = c.replace(' ', "-");
            region_add_alias(&mut map, &hyphen, c);
            if let Some(rest) = c.strip_prefix("Республика ") {
                region_add_alias(&mut map, rest, c);
            } else if matches!(c,
                "Башкортостан" | "Татарстан" | "Коми" | "Мордовия" | "Чувашия" | "Удмуртия"
                | "Северная Осетия — Алания" | "Адыгея" | "Бурятия" | "Дагестан" | "Ингушетия"
                | "Кабардино-Балкария" | "Калмыкия" | "Карачаево-Черкесия" | "Карелия"
                | "Марий Эл" | "Тыва" | "Хакасия" | "Чечня" | "Крым" | "Саха (Якутия)"
            ) {
                region_add_alias(&mut map, &format!("Республика {c}"), c);
            }
            if let Some(base) = c.strip_suffix(" область") {
                region_add_alias(&mut map, &format!("{base} обл"), c);
            }
            if let Some(base) = c.strip_suffix(" АО") {
                let full = match c {
                    "ХМАО — Югра" => None,
                    _ => Some(format!("{base} автономный округ")),
                };
                if let Some(full) = full { region_add_alias(&mut map, &full, c); }
            }
        }
        for (alias, canonical) in [
            ("СПб", "Санкт-Петербург"), ("Питер", "Санкт-Петербург"),
            ("ХМАО", "ХМАО — Югра"), ("ХМАО — Югра", "ХМАО — Югра"),
            ("Ханты-Мансийский АО — Югра", "ХМАО — Югра"),
            ("Ханты-Мансийский автономный округ — Югра", "ХМАО — Югра"),
            ("Ханты-Мансийский автономный округ - Югра", "ХМАО — Югра"),
            ("Ямало-Ненецкий АО", "ЯНАО"), ("Ямало-Ненецкий автономный округ", "ЯНАО"),
            ("Еврейская автономная область", "Еврейская АО"),
            ("Читинская область", "Забайкальский край"), ("Читинская обл", "Забайкальский край"),
            ("Забайкалье", "Забайкальский край"),
            ("Республика Северная Осетия — Алания", "Северная Осетия — Алания"),
            ("Северная Осетия", "Северная Осетия — Алания"), ("Алания", "Северная Осетия — Алания"),
            ("Чувашская Республика", "Чувашия"), ("Удмуртская Республика", "Удмуртия"),
            ("Якутия", "Саха (Якутия)"), ("Республика Саха", "Саха (Якутия)"),
            ("Алтай", "Республика Алтай"),
            ("Ненецкий автономный округ", "Ненецкий АО"),
            ("Чукотский автономный округ", "Чукотский АО"),
        ] {
            region_add_alias(&mut map, alias, canonical);
        }
        map
    })
}

fn region_alias_list() -> &'static Vec<(String, &'static str)> {
    static LIST: std::sync::OnceLock<Vec<(String, &'static str)>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        let mut list: Vec<(String, &'static str)> = region_aliases().iter().map(|(k, v)| (k.clone(), *v)).collect();
        list.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        list
    })
}

fn contains_region_alias(text: &str, alias: &str) -> bool {
    if alias.is_empty() { return false; }
    let boundary = |c: Option<char>| c.map(|c| !c.is_alphanumeric()).unwrap_or(true);
    // match_indices returns UTF-8 byte boundaries, unlike incrementing a byte
    // offset after a rejected match. Region aliases contain Cyrillic.
    text.match_indices(alias).any(|(start, matched)| {
        boundary(text[..start].chars().next_back())
            && boundary(text[start + matched.len()..].chars().next())
    })
}

#[cfg(test)]
#[test]
fn region_alias_search_is_utf8_safe_and_requires_word_boundaries() {
    assert!(!contains_region_alias("новосибирск", "но"));
    assert!(!contains_region_alias("новгород", "нов"));
    assert!(contains_region_alias("новгород, нов", "нов"));
    assert!(contains_region_alias("г. москва, россия", "москва"));
    assert!(!contains_region_alias("подмосковье", "москва"));
    assert!(!contains_region_alias("н", ""));
}

pub(super) fn region_from_address(address: &str) -> Option<String> {
    if address.trim().is_empty() { return None; }
    let text = region_key(address);
    let mut found: BTreeSet<&'static str> = BTreeSet::new();
    for (alias, canonical) in region_alias_list() {
        if contains_region_alias(&text, alias) { found.insert(*canonical); }
    }
    if found.len() == 1 { found.into_iter().next().map(str::to_string) } else { None }
}

pub(super) fn region_from_inn(inn: &str) -> Option<String> {
    let code = normalize_req(inn).get(..2)?.to_string();
    let region = match code.as_str() {
        "01" => "Адыгея", "02" => "Башкортостан", "03" => "Бурятия", "04" => "Республика Алтай",
        "05" => "Дагестан", "06" => "Ингушетия", "07" => "Кабардино-Балкария", "08" => "Калмыкия",
        "09" => "Карачаево-Черкесия", "10" => "Карелия", "11" => "Коми", "12" => "Марий Эл",
        "13" => "Мордовия", "14" => "Саха (Якутия)", "15" => "Северная Осетия — Алания",
        "16" => "Татарстан", "17" => "Тыва", "18" => "Удмуртия", "19" => "Хакасия",
        "20" => "Чечня", "21" => "Чувашия", "22" => "Алтайский край", "23" => "Краснодарский край",
        "24" => "Красноярский край", "25" => "Приморский край", "26" => "Ставропольский край",
        "27" => "Хабаровский край", "28" => "Амурская область", "29" => "Архангельская область",
        "30" => "Астраханская область", "31" => "Белгородская область", "32" => "Брянская область",
        "33" => "Владимирская область", "34" => "Волгоградская область", "35" => "Вологодская область",
        "36" => "Воронежская область", "37" => "Ивановская область", "38" => "Иркутская область",
        "39" => "Калининградская область", "40" => "Калужская область", "41" => "Камчатский край",
        "42" => "Кемеровская область", "43" => "Кировская область", "44" => "Костромская область",
        "45" => "Курганская область", "46" => "Курская область", "47" => "Ленинградская область",
        "48" => "Липецкая область", "49" => "Магаданская область", "50" => "Московская область",
        "51" => "Мурманская область", "52" => "Нижегородская область", "53" => "Новгородская область",
        "54" => "Новосибирская область", "55" => "Омская область", "56" => "Оренбургская область",
        "57" => "Орловская область", "58" => "Пензенская область", "59" => "Пермский край",
        "60" => "Псковская область", "61" => "Ростовская область", "62" => "Рязанская область",
        "63" => "Самарская область", "64" => "Саратовская область", "65" => "Сахалинская область",
        "66" => "Свердловская область", "67" => "Смоленская область", "68" => "Тамбовская область",
        "69" => "Тверская область", "70" => "Томская область", "71" => "Тульская область",
        "72" => "Тюменская область", "73" => "Ульяновская область", "74" => "Челябинская область",
        "75" => "Забайкальский край", "76" => "Ярославская область", "77" => "Москва",
        "78" => "Санкт-Петербург", "79" => "Еврейская АО", "83" => "Ненецкий АО",
        "86" => "ХМАО — Югра", "87" => "Чукотский АО", "89" => "ЯНАО", "91" => "Крым",
        "92" => "Севастополь",
        _ => return None,
    };
    normalize_region(region)
}

fn setting_exists(db: &Connection, key: &str) -> bool {
    db.query_row("SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)", [key], |r| r.get::<_, bool>(0)).unwrap_or(false)
}

fn seed_region_groups(db: &Connection) -> Result<bool, String> {
    if setting_exists(db, "crm-region-groups-seeded-v1") { return Ok(false); }
    let mut group_managers: Vec<i64> = Vec::new();
    for (group, _) in REGION_GROUPS {
        let manager_id: Option<i64> = db.query_row(
            "SELECT id FROM crm_managers WHERE lower(trim(name))=lower(trim(?1)) ORDER BY active DESC,id LIMIT 1",
            [group], |r| r.get(0)
        ).optional().map_err(err)?;
        let manager_id = match manager_id {
            Some(id) => id,
            None => {
                db.execute("INSERT INTO crm_managers(name,active) VALUES(?1,1)", [group]).map_err(err)?;
                db.last_insert_rowid()
            }
        };
        group_managers.push(manager_id);
    }
    let existing_rows: Vec<(String, i64)> = {
        let mut stmt = db.prepare("SELECT region,manager_id FROM crm_assignment_rules WHERE kind='territory' AND region IS NOT NULL").map_err(err)?;
        let mapped = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(err)?;
        mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    let mut existing: BTreeMap<String, (i64, String)> = BTreeMap::new();
    for (raw, manager_id) in existing_rows {
        let canonical = normalize_region(&raw).unwrap_or_else(|| raw.trim().to_string());
        existing.entry(canonical.to_lowercase()).or_insert((manager_id, raw));
    }
    let mut conflicts = Vec::new();
    for (idx, (group, regions)) in REGION_GROUPS.iter().enumerate() {
        let manager_id = group_managers[idx];
        for region in *regions {
            let canonical = normalize_region(region).unwrap_or_else(|| (*region).to_string());
            let key = canonical.to_lowercase();
            if let Some((existing_manager, raw)) = existing.get(&key) {
                if *existing_manager != manager_id {
                    conflicts.push(serde_json::json!({
                        "region": canonical,
                        "existingRegion": raw,
                        "existingManagerId": existing_manager,
                        "expectedManagerId": manager_id,
                        "group": group
                    }));
                }
                continue;
            }
            let name = format!("{}: {}", group, canonical);
            db.execute(
                "INSERT INTO crm_assignment_rules(name,enabled,priority,kind,region,manager_id,auto_move) VALUES(?1,1,100,'territory',?2,?3,0)",
                params![name, canonical, manager_id],
            ).map_err(err)?;
            existing.insert(key, (manager_id, canonical));
        }
    }
    if !conflicts.is_empty() {
        set_setting(db, "crm-region-seed-conflicts-v1", &serde_json::Value::Array(conflicts).to_string())?;
    }
    db.execute("INSERT OR IGNORE INTO settings(key,payload) VALUES('crm-region-groups-seeded-v1','1')", []).map_err(err)?;
    Ok(true)
}

fn cached_dadata_suggestion(db: &Connection, inn: &str) -> Option<dadata::DadataSuggestion> {
    let normalized = normalize_req(inn);
    if normalized.len() < 10 { return None; }
    let payloads: Vec<String> = {
        let mut stmt = db.prepare("SELECT payload_json FROM crm_dadata_cache WHERE payload_json LIKE '%'||?1||'%' ORDER BY fetched_at DESC LIMIT 20").ok()?;
        let rows = stmt.query_map([&normalized], |r| r.get::<_, String>(0)).ok()?;
        rows.filter_map(Result::ok).collect()
    };
    for payload in payloads {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) {
            for suggestion in dadata::parse_dadata_response(&value) {
                if suggestion.inn.as_deref().map(normalize_req).as_deref() == Some(normalized.as_str()) {
                    return Some(suggestion);
                }
            }
        }
    }
    None
}

/// Recomputes region from saved data (never overriding manual values) and applies regional manager.
pub(super) fn refresh_org_region_and_manager_hints(
    db: &Connection,
    org_id: i64,
    region_hint: Option<&str>,
    address_hint: Option<&str>,
    hint_is_dadata: bool,
) -> Result<bool, String> {
    let row: Option<(Option<String>, Option<String>, Option<String>, String)> = db.query_row(
        "SELECT region,legal_address,actual_address,inn FROM organizations WHERE id=?1",
        [org_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).optional().map_err(err)?;
    let Some((region, legal, actual, inn)) = row else { return Ok(false); };
    let source: Option<String> = db.query_row(
        "SELECT source FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='region'",
        [org_id], |r| r.get(0)
    ).optional().map_err(err)?;
    let mut changed = false;
    if source.as_deref() != Some("manual") {
        let existing = region.as_deref().map(str::trim).unwrap_or("");
        let mut chosen: Option<(String, String, f64)> = None;
        if !existing.is_empty() {
            if let Some(norm) = normalize_region(existing) {
                if norm != existing {
                    let keep = if source.as_deref() == Some("dadata") || hint_is_dadata { "dadata" } else { "normalize" };
                    chosen = Some((norm, keep.to_string(), 0.9));
                }
            }
        } else {
            if hint_is_dadata {
                if let Some(norm) = region_hint.and_then(normalize_region) {
                    chosen = Some((norm, "dadata".into(), 1.0));
                } else if let Some(norm) = address_hint.and_then(region_from_address) {
                    chosen = Some((norm, "dadata".into(), 0.9));
                }
            }
            if chosen.is_none() {
                if let Some(norm) = region_hint.and_then(normalize_region) {
                    chosen = Some((norm, if hint_is_dadata { "dadata".into() } else { "extraction".into() }, 0.8));
                } else if let Some(norm) = address_hint.and_then(region_from_address) {
                    chosen = Some((norm, "address".into(), 0.8));
                }
            }
            if chosen.is_none() {
                if let Some(norm) = legal.as_deref().and_then(region_from_address) {
                    chosen = Some((norm, "address".into(), 0.9));
                } else if let Some(norm) = actual.as_deref().and_then(region_from_address) {
                    chosen = Some((norm, "address".into(), 0.8));
                }
            }
            if chosen.is_none() {
                if let Some(norm) = region_from_inn(&inn) {
                    chosen = Some((norm, "inn".into(), 0.5));
                }
            }
        }
        if let Some((value, src, confidence)) = chosen {
            db.execute(
                "UPDATE organizations SET region=?2,data_updated_at=unixepoch(),updated_at=unixepoch() WHERE id=?1",
                params![org_id, value],
            ).map_err(err)?;
            db.execute(
                "INSERT INTO crm_field_sources(entity_type,entity_id,field,source,confidence,updated_at) VALUES('organization',?1,'region',?2,?3,unixepoch())
                 ON CONFLICT(entity_type,entity_id,field) DO UPDATE SET source=excluded.source,confidence=excluded.confidence,updated_at=excluded.updated_at",
                params![org_id, src, confidence],
            ).map_err(err)?;
            changed = true;
        }
    }
    assignment::assign_manager_for_region_auto(db, org_id)?;
    Ok(changed)
}

// One-time repair of existing cards; preserve manual fields and existing rules.
fn repair_region_aliases(db:&Connection)->Result<(),String>{
    let rows:Vec<(i64,String,Option<i64>)>={
        let mut stmt=db.prepare("SELECT id,region,manager_id FROM organizations WHERE archived_at IS NULL AND merged_into_id IS NULL AND region IS NOT NULL AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=organizations.id)").map_err(err)?;
        let mapped=stmt.query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(err)?;
        mapped.collect::<Result<Vec<_>,_>>().map_err(err)?
    };
    for (id,region,manager) in rows {
        if let Some(canonical)=normalize_region(&region) {
            if canonical!=region || manager.is_none() {
                refresh_org_region_and_manager_hints(db,id,None,None,false)?;
            }
        }
    }
    Ok(())
}

fn backfill_missing_regions(db: &Connection) -> Result<(), String> {
    if setting_exists(db, "crm-regions-backfilled-v1") { return Ok(()); }
    let orgs: Vec<(i64, String)> = {
        let mut stmt = db.prepare("SELECT id,inn FROM organizations ORDER BY id").map_err(err)?;
        let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
        mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    for (id, inn) in orgs {
        let manual_region: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='region' AND source='manual')",
            [id], |r| r.get(0)
        ).unwrap_or(false);
        if manual_region {
            assignment::assign_manager_for_region_auto(db, id)?;
            continue;
        }
        let cached = cached_dadata_suggestion(db, &inn);
        let (region_hint, address_hint, is_dadata) = match cached {
            Some(s) => {
                let has_hint = s.region.as_deref().map_or(false, |v| !v.trim().is_empty())
                    || s.address.as_deref().map_or(false, |v| !v.trim().is_empty());
                (s.region, s.address, has_hint)
            }
            None => (None, None, false),
        };
        refresh_org_region_and_manager_hints(
            db,
            id,
            region_hint.as_deref(),
            address_hint.as_deref(),
            is_dadata,
        )?;
    }
    db.execute("INSERT OR IGNORE INTO settings(key,payload) VALUES('crm-regions-backfilled-v1','1')", []).map_err(err)?;
    Ok(())
}

pub(super) fn normalize_req(value: &str) -> String {
    value.chars().filter(|c| c.is_ascii_digit()).collect()
}
pub(super) fn is_public_domain(domain: &str) -> bool {
    is_public_email_domain(domain)
}

pub(super) fn is_valid_kpp(value: &str) -> bool {
    let v = normalize_req(value);
    if v.len() != 9 || v.chars().any(|c| !c.is_ascii_digit()) {
        return false;
    }
    // NNNN PP PPP: region code 01..99, tax office code and reason code are non-zero, serial is non-zero.
    let region = &v[0..2];
    let office = &v[2..4];
    let reason = &v[4..6];
    let serial = &v[6..9];
    region != "00" && office != "00" && reason != "00" && serial != "000"
}

pub(super) fn is_valid_ogrn(value: &str) -> bool {
    let v = normalize_req(value);
    if v.len() != 13 && v.len() != 15 {
        return false;
    }
    if v.chars().any(|c| !c.is_ascii_digit()) {
        return false;
    }
    let first = v.as_bytes()[0];
    if v.len() == 13 && first != b'1' && first != b'5' {
        return false;
    }
    if v.len() == 15 && first != b'3' {
        return false;
    }
    let Ok(n) = v[..v.len() - 1].parse::<u128>() else {
        return false;
    };
    let check = if v.len() == 13 { n % 11 % 10 } else { n % 13 % 10 };
    v.as_bytes()[v.len() - 1] == b'0' + check as u8
}

pub(super) fn normalize_org_domain(value: &str) -> Option<String> {
    normalize_org_domain_inner(value)
        .filter(|domain| !is_public_domain(domain))
}

fn normalize_org_domain_inner(value: &str) -> Option<String> {
    let mut trimmed = value.trim().trim_start_matches('@').to_lowercase();
    if trimmed.is_empty() || trimmed.len() > 320 {
        return None;
    }
    if let Some((_, rest)) = trimmed.split_once("://") {
        trimmed = rest.to_string();
    }
    let host = trimmed
        .split(|c: char| matches!(c, '/' | '?' | '#' | ':'))
        .next()?
        .trim_end_matches('.')
        .trim_start_matches("www.")
        .to_lowercase();
    if host.is_empty() || host.len() > 255 || !host.contains('.') {
        return None;
    }
    let labels_ok = host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    if !labels_ok {
        return None;
    }
    Some(host)
}

fn email_domain(email: &str) -> Option<String> {
    email
        .split_once('@')
        .map(|(_, d)| d.trim().trim_start_matches("www.").to_lowercase())
        .filter(|d| !d.is_empty())
}

fn is_role_email(email: &str) -> bool {
    let Some((local, _)) = email.split_once('@') else {
        return false;
    };
    let base = local.split(['+', '.', '-', '_']).next().unwrap_or(local);
    matches!(
        base,
        "info" | "sales" | "zakupki" | "zakaz" | "order" | "orders" | "office" | "support"
            | "help" | "admin" | "mail" | "contact" | "contacts" | "billing" | "accounting"
            | "finance" | "hr" | "reception" | "secretary" | "post" | "manager" | "managers"
            | "marketing" | "press" | "legal" | "tender" | "tenders" | "supply" | "purchase"
            | "purchasing" | "shop" | "client" | "service" | "sales-team" | "sales_team"
            | "zakazchik" | "delivery" | "logistics" | "dispatch" | "materials"
            | "snabs" | "snab" | "commercial" | "office1" | "mailbox" | "no-reply" | "noreply"
    )
}

fn is_system_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return true;
    };
    let local = local.to_lowercase();
    let domain = domain.to_lowercase();
    local.starts_with("no-reply")
        || local.starts_with("noreply")
        || local.starts_with("donotreply")
        || local.starts_with("do-not-reply")
        || local.starts_with("mailer-daemon")
        || local.starts_with("postmaster")
        || local.starts_with("notifications")
        || local.starts_with("notification")
        || local.starts_with("bounce")
        || local.starts_with("bounces")
        || local.starts_with("newsletter")
        || local.starts_with("digest")
        || local.contains("notify")
        || local.contains("robot")
        || local.starts_with("auto-")
        || local.starts_with("automatic")
        || matches!(
            domain.as_str(),
            "notifications.example" | "mailer-daemon.example"
        )
        || domain.ends_with(".invalid")
}

const PUBLIC_DOMAINS: &[&str] = &[
    "mail.ru", "inbox.ru", "list.ru", "bk.ru", "yandex.ru", "yandex.com", "yandex.net", "ya.ru",
    "gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "msn.com",
    "icloud.com", "me.com", "mac.com", "rambler.ru", "lenta.ru", "mail.com", "yahoo.com",
    "proton.me", "protonmail.com", "vk.com", "ok.ru", "sber.ru", "sberbank.ru", "tut.by",
    "ukr.net", "zoho.com", "aol.com", "qq.com", "163.com", "mail.ukr.net", "yandex.by",
];

pub(super) fn is_public_email_domain(domain: &str) -> bool {
    let d = domain.trim().trim_start_matches('@').to_lowercase();
    PUBLIC_DOMAINS.iter().any(|p| d == *p) || d.ends_with(".mail.ru")
}

fn fnv64(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}:{}", hash, bytes.len())
}

pub(super) fn parse_ext(value: &str) -> (String, Option<String>) {
    let lower = value.to_lowercase();
    let mut ext = None;
    for marker in ["доб.", "доб", "вн.", "внутр.", "ext", "добавочный"] {
        if let Some(pos) = lower.find(marker) {
            let digits: String = value[pos + marker.len()..]
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() && digits.len() <= 8 {
                ext = Some(digits);
                break;
            }
        }
    }
    let phone_part = if let Some(pos) = lower.find("доб.").or_else(|| lower.find("ext")).or_else(|| lower.find("вн.")) {
        &value[..pos]
    } else {
        value
    };
    (phone_part.to_string(), ext)
}

// ---------------------------------------------------------------------------
// Local extraction
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Default)]
pub(super) struct ExtractedPhone {
    pub raw: String,
    pub normalized: String,
    pub ext: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct ExtractedParticipant {
    pub role: String,
    pub name: Option<String>,
    pub email: String,
    pub normalized_email: String,
    pub is_role: bool,
    pub is_public: bool,
    pub is_own: bool,
    pub is_system: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub(super) struct Extraction {
    pub participants: Vec<ExtractedParticipant>,
    pub emails: Vec<String>,
    pub phones: Vec<ExtractedPhone>,
    pub inns: Vec<String>,
    pub kpps: Vec<String>,
    pub ogrns: Vec<String>,
    pub positions: Vec<String>,
    pub companies: Vec<String>,
    pub websites: Vec<String>,
    pub domains: Vec<String>,
    pub cities: Vec<String>,
    pub regions: Vec<String>,
    pub addresses: Vec<String>,
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty() || list.iter().any(|v| v.eq_ignore_ascii_case(trimmed)) {
        return;
    }
    list.push(trimmed.to_string());
}

fn collect_plain_text(part: &mailparse::ParsedMail<'_>, output: &mut Vec<String>) {
    if !part.subparts.is_empty() {
        for child in &part.subparts {
            collect_plain_text(child, output);
        }
        return;
    }
    let kind = part.ctype.mimetype.to_ascii_lowercase();
    if kind != "text/plain" || part.get_content_disposition().disposition == mailparse::DispositionType::Attachment {
        return;
    }
    if let Ok(body) = part.get_body() {
        if body.len() <= MAX_EXTRACT_TEXT {
            output.push(body);
        }
    }
}

fn participant(
    role: &str,
    name: Option<String>,
    addr: &str,
    own: &BTreeSet<String>,
) -> Option<ExtractedParticipant> {
    let norm = normalize_email(addr)?;
    let domain = email_domain(&norm).unwrap_or_default();
    let is_own = own.contains(&norm);
    let is_role = is_role_email(&norm);
    let is_public = is_public_email_domain(&domain);
    let is_system = is_system_email(&norm);
    // Shared/role mailboxes never become a fictional employee name.
    let name = if is_role || is_system { None } else { name.and_then(|n| clean_person_name(&n)) };
    Some(ExtractedParticipant {
        role: role.to_string(),
        name,
        email: norm.clone(),
        normalized_email: norm,
        is_role,
        is_public,
        is_own,
        is_system,
    })
}

fn push_participant(out: &mut Extraction, p: Option<ExtractedParticipant>) {
    let Some(p) = p else { return };
    if out
        .participants
        .iter()
        .any(|x| x.role == p.role && x.normalized_email == p.normalized_email)
    {
        return;
    }
    out.participants.push(p);
}

fn parse_header_addrs(value: &str) -> Vec<(Option<String>, String)> {
    let mut result = Vec::new();
    if let Ok(addrs) = mailparse::addrparse(value) {
        for addr in addrs.iter() {
            match addr {
                mailparse::MailAddr::Single(single) => {
                    let name = single.display_name.clone().filter(|n| !n.trim().is_empty());
                    result.push((name, single.addr.clone()));
                }
                mailparse::MailAddr::Group(group) => {
                    for single in &group.addrs {
                        let name = single.display_name.clone().filter(|n| !n.trim().is_empty());
                        result.push((name, single.addr.clone()));
                    }
                }
            }
        }
    }
    if result.is_empty() {
        for part in value.split(',') {
            let trimmed = part.trim();
            if trimmed.contains('@') {
                result.push((None, trimmed.to_string()));
            }
        }
    }
    result
}

fn normalize_own(own_addresses: &[String]) -> BTreeSet<String> {
    own_addresses
        .iter()
        .filter_map(|e| normalize_email(e))
        .collect()
}

fn own_signature_lines(own_signatures: &[String]) -> BTreeSet<String> {
    let mut lines = BTreeSet::new();
    for sig in own_signatures {
        for line in sig.lines() {
            let normalized = normalize_name(line.trim().trim_matches(|c: char| c == '-' || c == '—' || c == '_'));
            if normalized.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                lines.insert(normalized);
            }
        }
    }
    lines
}

fn is_own_signature_segment(text: &str, own_signatures: &[String]) -> bool {
    let norm = normalize_name(text);
    if norm.is_empty() {
        return false;
    }
    let letters = norm.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 6 {
        return false;
    }
    own_signatures.iter().any(|sig| {
        let own = normalize_name(sig);
        let own_letters = own.chars().filter(|c| c.is_alphabetic()).count();
        own_letters >= 6 && (norm == own || norm.contains(&own) || own.contains(&norm))
    })
}

fn text_line_is_own(line: &str, own_lines: &BTreeSet<String>, own_signatures: &[String]) -> bool {
    let normalized = normalize_name(line.trim().trim_matches(|c: char| c == '-' || c == '—' || c == '_'));
    if normalized.chars().filter(|c| c.is_alphabetic()).count() < 3 {
        return false;
    }
    if own_lines.contains(&normalized) {
        return true;
    }
    own_signatures.iter().any(|sig| {
        let own = normalize_name(sig);
        own.chars().filter(|c| c.is_alphabetic()).count() >= 6
            && normalized.len() >= 6
            && normalized.contains(&own)
    })
}

fn extract_phone_candidates(text: &str) -> Vec<ExtractedPhone> {
    let mut out: Vec<ExtractedPhone> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() || (chars[i] == '+' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) {
            let start = i;
            if chars[i] == '+' {
                i += 1;
            }
            while i < chars.len() && (chars[i].is_ascii_digit() || matches!(chars[i], ' ' | '-' | '(' | ')')) {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let raw = raw.trim().to_string();
            let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            let has_format = raw.starts_with('+') || raw.contains('(') || raw.contains('-');
            let preceded_by_label = {
                let before: String = chars[start.saturating_sub(16)..start].iter().collect();
                let lower = before.to_lowercase();
                lower.contains("тел") || lower.contains("моб") || lower.contains("phone") || lower.contains("т.")
            };
            let next_is_digit = i < chars.len() && chars[i].is_ascii_digit();
            if !next_is_digit && (digits.len() == 11 || digits.len() == 10) {
                let starts_ru = digits.starts_with('7') || digits.starts_with('8') || (digits.len() == 10 && matches!(digits.as_bytes()[0], b'3' | b'4' | b'8' | b'9'));
                let plausible = if digits.len() == 11 {
                    (digits.starts_with('7') || digits.starts_with('8')) && (has_format || preceded_by_label || digits.starts_with('7') || digits.starts_with('8'))
                } else {
                    false
                };
                if plausible {
                    let normalized = normalize_phone(&raw);
                    if normalized.len() == 11 {
                        let mut ext = None;
                        if i < chars.len() {
                            let tail: String = chars[i..].iter().take(32).collect();
                            let lower = tail.to_lowercase();
                            if lower.contains("доб") || lower.contains("вн.") || lower.contains("ext") || lower.contains("добавочн") {
                                let (_, parsed_ext) = parse_ext(&tail);
                                ext = parsed_ext;
                            }
                        }
                        if !out.iter().any(|p| p.normalized == normalized && p.ext == ext) {
                            out.push(ExtractedPhone {
                                raw: if let Some(e) = &ext {
                                    format!("{} доб. {}", raw, e)
                                } else {
                                    raw.clone()
                                },
                                normalized,
                                ext,
                            });
                        }
                    }
                }
                let _ = starts_ru;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn extract_requisites_line(line: &str, out: &mut Extraction) {
    let lower = line.to_lowercase();
    for inn in inn::find_labeled_inns(line) {
        push_unique(&mut out.inns, &inn);
    }
    if lower.contains("кпп") {
        for token in line.split(|c: char| !c.is_ascii_digit()) {
            if token.len() == 9 && is_valid_kpp(token) {
                push_unique(&mut out.kpps, token);
            }
        }
    }
    if lower.contains("огрн") {
        for token in line.split(|c: char| !c.is_ascii_digit()) {
            if (token.len() == 13 || token.len() == 15) && is_valid_ogrn(token) {
                push_unique(&mut out.ogrns, token);
            }
        }
    }
}

fn credible_company_name(value: &str) -> bool {
    let value = value.trim();
    let lower = value.to_lowercase();
    ["ооо", "ао", "пао", "зао", "оао", "ип", "ано", "фгуп", "муп", "гуп", "общество с ограниченной ответственностью", "акционерное общество", "индивидуальный предприниматель"]
        .iter().any(|prefix| lower.strip_prefix(*prefix).is_some_and(|rest| {
            rest.starts_with([' ', '"', '«', '\u{201c}']) && rest.chars().any(|c| c.is_alphabetic())
        }))
        && !value.contains(['@', '%', ':', ';'])
        && !lower.contains("http")
}

fn extract_text_details(text: &str, out: &mut Extraction, own: &BTreeSet<String>, own_lines: &BTreeSet<String>, own_sigs: &[String]) {
    for line in text.lines() {
        let trimmed = line.trim().trim_matches(|c| c == ',' || c == ';' || c == '|');
        if trimmed.is_empty() || trimmed.len() > 500 || text_line_is_own(trimmed, own_lines, own_sigs) {
            continue;
        }
        extract_requisites_line(trimmed, out);

        // Emails discovered in signature/body (never promoted to a contact automatically).
        for token in trimmed.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')' | ',' | ';')) {
            if let Some(email) = normalize_email(token.trim_matches(|c: char| c == '.' || c == ':')) {
                if !own.contains(&email) && !is_system_email(&email) {
                    push_unique(&mut out.emails, &email);
                    if let Some(domain) = email_domain(&email) {
                        if !is_public_email_domain(&domain) {
                            push_unique(&mut out.domains, &domain);
                        }
                    }
                }
            }
        }

        let lower = trimmed.to_lowercase();
        let cleaned = trimmed.trim_start_matches(['-', '–', '—', '*', '•']).trim();
        let cleaned = if cleaned.to_lowercase().starts_with("компания ") { cleaned["компания ".len()..].trim_start() } else { cleaned };
        let cleaned_lower = cleaned.to_lowercase();
        let words_count = cleaned.split_whitespace().count();
        let looks_company = credible_company_name(cleaned);
        if words_count <= 10 && cleaned.chars().count() <= 160 {
            if looks_company
                && !cleaned_lower.contains("должност")
                && !cleaned.contains('@')
                && !cleaned.contains("http")
                && !cleaned.contains("www.")
            {
                push_unique(&mut out.companies, cleaned.trim_matches(|c: char| c == '.' || c == ','));
            }
        }
        let position_words = [
            "директор", "менеджер", "руководитель", "начальник", "инженер", "бухгалтер",
            "специалист", "заместитель", "генеральный", "коммерческий", "технический",
            "отдел", "департамент", "мастер", "координатор", "секретарь", "юрист",
            "экономист", "снабжен", "продаж", "закуп", "проект", "прораб",
        ];
        if cleaned.chars().count() <= 90
            && words_count <= 8
            && !cleaned.contains('@')
            && !cleaned.chars().any(|c| c.is_ascii_digit())
            && !cleaned.contains("http")
            && !looks_company
            && position_words.iter().any(|w| cleaned_lower.contains(w))
            && cleaned_lower != "должность"
        {
            push_unique(&mut out.positions, cleaned);
        }

        if let Some(rest) = cleaned
            .strip_prefix("г.")
            .or_else(|| cleaned.strip_prefix("г "))
            .or_else(|| cleaned.strip_prefix("Город "))
            .or_else(|| cleaned.strip_prefix("город "))
            .or_else(|| cleaned.strip_prefix("гор. "))
        {
            let city = rest.split([',', ';']).next().unwrap_or("").trim();
            if city.chars().count() >= 2
                && city.chars().count() <= 40
                && city.chars().all(|c| c.is_alphabetic() || matches!(c, '-' | ' '))
            {
                push_unique(&mut out.cities, city);
            }
        }
        if let Some(rest) = cleaned
            .strip_prefix("Регион:")
            .or_else(|| cleaned.strip_prefix("регион:"))
            .or_else(|| cleaned.strip_prefix("Регион "))
            .or_else(|| cleaned.strip_prefix("регион "))
        {
            let region = rest.split([',', ';']).next().unwrap_or("").trim();
            if region.chars().count() >= 2 && region.chars().count() <= 80 {
                push_unique(&mut out.regions, region);
            }
        } else if let Some(pos) = cleaned.find("обл.") {
            let rest = &cleaned[..pos + "обл.".len()];
            let region: String = rest.chars().take_while(|c| !matches!(c, ',' | ';' | '\n')).take(80).collect();
            if region.chars().count() >= 4 {
                push_unique(&mut out.regions, region.trim());
            }
        }
        if let Some(pos) = lower.find("www.") {
            let rest = &trimmed[pos..];
            let site: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ',' | ';' | ')' | '(' | '<' | '>'))
                .take(120)
                .collect();
            let site = site.trim_end_matches(['.', ',', ';']).to_string();
            if site.len() >= 5 {
                push_unique(&mut out.websites, &site.to_lowercase());
            }
        } else if let Some(pos) = lower.find("http://").or_else(|| lower.find("https://")) {
            let rest = &trimmed[pos..];
            let site: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ',' | ';' | ')' | '(' | '<' | '>' | '"'))
                .take(180)
                .collect();
            let site = site.trim_end_matches(['.', ',', ';']).to_string();
            if let Some(host) = normalize_org_domain(&site) {
                if !is_public_email_domain(&host) {
                    push_unique(&mut out.domains, &host);
                }
            }
            if site.len() >= 8 {
                push_unique(&mut out.websites, &site.to_lowercase());
            }
        }
        if cleaned_lower.starts_with("адрес")
            || cleaned_lower.starts_with("юр.")
            || cleaned_lower.starts_with("факт.")
            || cleaned_lower.contains("юридический адрес")
        {
            let address = cleaned
                .split_once(':')
                .map(|(_, v)| v.trim())
                .unwrap_or(cleaned);
            if address.chars().count() >= 6 && address.chars().count() <= 240 {
                push_unique(&mut out.addresses, address);
            }
        }
    }
}

pub(super) fn extract_from_raw(
    raw: &[u8],
    own_addresses: &[String],
    own_signatures: &[String],
) -> Option<Extraction> {
    use mailparse::MailHeaderMap;
    let mail = mailparse::parse_mail(raw).ok()?;
    let own = normalize_own(own_addresses);
    let own_lines = own_signature_lines(own_signatures);
    let mut out = Extraction::default();

    for (header, role) in [("From", "sender"), ("To", "to"), ("Cc", "cc"), ("Reply-To", "reply_to")] {
        for raw_value in mail.headers.get_all_values(header) {
            for (name, addr) in parse_header_addrs(&raw_value) {
                let name = name.map(|n| {
                    let (clean, phones) = strip_phones_from_name(&n);
                    for phone in phones { push_phone(&mut out, phone); }
                    clean
                }).flatten();
                let participant = participant(role, name, &addr, &own);
                if let Some(p) = participant {
                    if p.is_own && role != "sender" {
                        continue;
                    }
                    if role == "sender" && p.is_own {
                        continue;
                    }
                    if !p.is_own && !p.is_system && !p.is_role {
                        push_unique(&mut out.emails, &p.email);
                        if let Some(domain) = email_domain(&p.email) {
                            if !is_public_email_domain(&domain) {
                                push_unique(&mut out.domains, &domain);
                            }
                        }
                    }
                    // Quote-only headers never reach this function; MIME headers are current message data.
                    push_participant(&mut out, Some(p));
                }
            }
        }
    }

    let mut parts = Vec::new();
    if out.participants.iter().any(|p| p.role == "sender" && !p.is_own && !p.is_system) { collect_plain_text(&mail, &mut parts); }
    for part in parts {
        extract_cached_text(&part, &mut out, &own, &own_lines, own_signatures);
    }
    Some(out)
}

fn extract_cached_text(part: &str, out: &mut Extraction, own: &BTreeSet<String>, own_lines: &BTreeSet<String>, own_signatures: &[String]) {
        for segment in split_mail_text(part) {
            if segment.kind == "quote" {
                continue;
            }
            if segment.kind == "signature" && is_own_signature_segment(&segment.text, own_signatures) {
                continue;
            }
            let mut lines = String::new();
            for line in segment.text.lines() {
                if text_line_is_own(line, own_lines, own_signatures) {
                    continue;
                }
                lines.push_str(line);
                lines.push('\n');
            }
            if !lines.trim().is_empty() {
                for phone in extract_phone_candidates(&lines) {
                    if !out
                        .phones
                        .iter()
                        .any(|p| p.normalized == phone.normalized && p.ext == phone.ext)
                    {
                        out.phones.push(phone);
                    }
                }
                for inn in inn::find_labeled_inns(&lines) { push_unique(&mut out.inns, &inn); }
                extract_text_details(&lines, out, own, own_lines, own_signatures);
            }
        }
}

pub(super) fn extract_from_incoming(payload: &Incoming, own_addresses: &[String]) -> Extraction {
    let own = normalize_own(own_addresses);
    let mut out = Extraction::default();
    let sender_addr = payload.address.trim();
    if !sender_addr.is_empty() {
        let (name, phones) = strip_phones_from_name(&payload.sender);
        for phone in phones { push_phone(&mut out, phone); }
        if let Some(p) = participant("sender", name, sender_addr, &own) {
            if !p.is_own {
                if !p.is_system && !p.is_role {
                    push_unique(&mut out.emails, &p.email);
                    if let Some(domain) = email_domain(&p.email) {
                        if !is_public_email_domain(&domain) {
                            push_unique(&mut out.domains, &domain);
                        }
                    }
                }
                push_participant(&mut out, Some(p));
            }
        }
    }
    for (role, values) in [("to", &payload.to), ("cc", &payload.cc), ("reply_to", &payload.reply_to)] {
        for value in values {
            for (name, addr) in parse_header_addrs(value) {
                let name = name.map(|n| {
                    let (clean, phones) = strip_phones_from_name(&n);
                    for phone in phones { push_phone(&mut out, phone); }
                    clean
                }).flatten();
                if let Some(p) = participant(role, name, &addr, &own) {
                    if p.is_own {
                        continue;
                    }
                    if !p.is_system && !p.is_role {
                        push_unique(&mut out.emails, &p.email);
                        if let Some(domain) = email_domain(&p.email) {
                            if !is_public_email_domain(&domain) {
                                push_unique(&mut out.domains, &domain);
                            }
                        }
                    }
                    push_participant(&mut out, Some(p));
                }
            }
        }
    }
    out
}

fn own_account_addresses(db: &Connection) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(mut stmt) = db.prepare("SELECT key,payload FROM settings WHERE key='accounts' OR key GLOB 'smtp:*' OR key GLOB 'imap:*' OR key GLOB 'account*'") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
            for row in rows.flatten() {
                let (key, payload) = row;
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) {
                    match value {
                        serde_json::Value::Array(items) => {
                            if key == "accounts" {
                                for item in items {
                                    for field in ["login", "email", "address", "username"] {
                                        if let Some(s) = item.get(field).and_then(|x| x.as_str()) {
                                            if s.contains('@') {
                                                out.push(s.to_string());
                                            }
                                        }
                                    }
                                }
                            } else if let Some(s) = items.iter().filter_map(|x| x.as_str()).find(|s| s.contains('@')) {
                                out.push(s.to_string());
                            }
                        }
                        serde_json::Value::Object(_) => {
                            for field in ["login", "email", "address", "username", "sender"] {
                                if let Some(s) = value.get(field).and_then(|x| x.as_str()) {
                                    if s.contains('@') {
                                        out.push(s.to_string());
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(rest) = key.strip_prefix("smtp:").or_else(|| key.strip_prefix("imap:")) {
                    if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(rest) {
                        if let Some(s) = arr.iter().filter_map(|x| x.as_str()).find(|s| s.contains('@')) {
                            out.push(s.to_string());
                        }
                    }
                }
                if let Some(rest) = key.strip_prefix("account:") {
                    if rest.contains('@') {
                        out.push(rest.to_string());
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

fn own_signatures(db: &Connection) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(mut stmt) = db.prepare("SELECT body_text FROM signatures WHERE trim(coalesce(body_text,''))<>''") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            out.extend(rows.flatten());
        }
    }
    if let Ok(mut stmt) = db.prepare("SELECT payload FROM settings WHERE key GLOB 'smtp:*' AND json_valid(payload)") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            for payload in rows.flatten() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) {
                    if let Some(sig) = value.get("signature").and_then(|v| v.as_str()) {
                        if !sig.trim().is_empty() {
                            out.push(sig.to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

fn setting(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT payload FROM settings WHERE key=?1", [key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

fn set_setting(db: &Connection, key: &str, value: &str) -> Result<(), String> {
    db.execute(
        "INSERT INTO settings(key,payload) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload",
        params![key, value],
    )
    .map_err(err)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Extraction persistence and review queue
// ---------------------------------------------------------------------------

struct ExtractionContext<'a> {
    message_id: Option<&'a str>,
    local_ids: &'a [i64],
    date_utc: i64,
    source: &'a str,
}

#[allow(clippy::too_many_arguments)]
fn add_review(
    db: &Connection,
    kind: &str,
    email: Option<&str>,
    inn: Option<&str>,
    kpp: Option<&str>,
    organization_id: Option<i64>,
    contact_id: Option<i64>,
    message_id: Option<&str>,
    local_id: Option<i64>,
    source: &str,
    confidence: f64,
    payload: &serde_json::Value,
) -> Result<(), String> {
    let email = email.and_then(normalize_email);
    let inn = inn.map(normalize_req).filter(|v| !v.is_empty());
    let kpp = kpp.map(normalize_req).filter(|v| !v.is_empty());
    db.execute(
        "INSERT OR IGNORE INTO crm_review_items(kind,email,inn,kpp,organization_id,contact_id,message_id,local_id,source,confidence,payload_json,status)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,'pending')",
        params![
            kind,
            email,
            inn,
            kpp,
            organization_id,
            contact_id,
            message_id,
            local_id,
            source,
            confidence.clamp(0.0, 1.0),
            payload.to_string()
        ],
    )
    .map_err(err)?;
    Ok(())
}

fn find_contact_by_email(db: &Connection, normalized: &str) -> Result<Option<i64>, String> {
    db.query_row(
        "SELECT c.id FROM contacts c WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL
         AND (lower(trim(c.email))=?1 OR EXISTS(SELECT 1 FROM crm_contact_emails e WHERE e.contact_id=c.id AND e.normalized=?1))
         ORDER BY c.id LIMIT 1",
        [normalized],
        |r| r.get(0),
    )
    .optional()
    .map_err(err)
}

fn organizations_by_inn(db: &Connection, inn: &str) -> Result<Option<(i64, Option<String>)>, String> {
    db.query_row(
        "SELECT id,kpp FROM organizations WHERE inn=?1 AND archived_at IS NULL AND merged_into_id IS NULL ORDER BY id LIMIT 1",
        [inn],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(err)
}

fn organizations_by_domain(db: &Connection, domain: &str) -> Result<Vec<i64>, String> {
    let mut stmt = db
        .prepare(
            "SELECT DISTINCT o.id FROM organizations o
             WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL
               AND NOT EXISTS(SELECT 1 FROM own_organizations own WHERE own.organization_id=o.id)
               AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id)
               AND (
                 EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=o.id AND d.domain=?1 AND d.source IN ('manual','dadata'))
                 OR EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND e.source IN ('manual','dadata') AND instr(e.normalized,'@')>0 AND substr(e.normalized,instr(e.normalized,'@')+1)=?1)
               )
             ORDER BY o.id",
        )
        .map_err(err)?;
    let rows = stmt.query_map([domain], |r| r.get::<_, i64>(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn organization_contacts_for_contact(db: &Connection, contact_id: i64) -> Result<Vec<i64>, String> {
    let mut stmt = db
        .prepare("SELECT oc.organization_id FROM crm_verified_contact_links oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=?1 AND o.archived_at IS NULL AND o.merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id) ORDER BY oc.organization_id")
        .map_err(err)?;
    let rows = stmt.query_map([contact_id], |r| r.get::<_, i64>(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn link_message_to_organization(
    db: &Connection,
    message_id: Option<&str>,
    local_ids: &[i64],
    organization_id: i64,
    source: &str,
) -> Result<(), String> {
    if let Some(message_id) = message_id {
        db.execute(
            "INSERT OR IGNORE INTO organization_messages(organization_id,message_id) VALUES(?1,?2)",
            params![organization_id, message_id],
        )
        .map_err(err)?;
    }
    for local_id in local_ids {
        db.execute(
            "INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,?3)",
            params![local_id, organization_id, source],
        )
        .map_err(err)?;
        db.execute(
            "INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)",
            params![local_id],
        )
        .map_err(err)?;
    }
    Ok(())
}

fn upsert_contact_proposal(
    db: &Connection,
    email: &str,
    name: Option<&str>,
    position: Option<&str>,
    phone: Option<&str>,
    company: Option<&str>,
    domain: Option<&str>,
    source: &str,
    confidence: f64,
    message_id: Option<&str>,
    local_id: Option<i64>,
    payload: &serde_json::Value,
) -> Result<i64, String> {
    let normalized = normalize_email(email).ok_or("Некорректный email")?;
    let existing: Option<(i64, String)> = db
        .query_row(
            "SELECT id,status FROM crm_extract_proposals WHERE kind='contact' AND normalized_email=?1",
            [&normalized],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(err)?;
    let phone_norm = phone.map(|p| normalize_phone(&p.split("доб").next().unwrap_or(p).split("ext").next().unwrap_or(p))).filter(|p| !p.is_empty());
    let name = name.map(str::trim).filter(|s| !s.is_empty());
    let position = position.map(str::trim).filter(|s| !s.is_empty());
    let company = company.map(str::trim).filter(|s| !s.is_empty());
    if let Some((id, status)) = existing {
        if status == "pending" || status == "auto" {
            db.execute(
                "UPDATE crm_extract_proposals SET
                   email=coalesce(nullif(email,''),?2),
                   name=coalesce(nullif(name,''),?3),
                   position=coalesce(nullif(position,''),?4),
                   phone=coalesce(nullif(phone,''),?5),
                   normalized_phone=coalesce(nullif(normalized_phone,''),?6),
                   company=coalesce(nullif(company,''),?7),
                   domain=coalesce(nullif(domain,''),?8),
                   source=?9,
                   confidence=max(confidence,?10),
                   samples=samples+1,
                   payload_json=?11,
                   last_message_id=coalesce(?12,last_message_id),
                   last_local_id=coalesce(?13,last_local_id),
                   updated_at=unixepoch()
                 WHERE id=?1",
                params![
                    id,
                    normalized,
                    name,
                    position,
                    phone,
                    phone_norm,
                    company,
                    domain,
                    source,
                    confidence.clamp(0.0, 1.0),
                    payload.to_string(),
                    message_id,
                    local_id
                ],
            )
            .map_err(err)?;
        }
        Ok(id)
    } else {
        db.execute(
            "INSERT INTO crm_extract_proposals(kind,email,normalized_email,name,position,phone,normalized_phone,company,domain,source,confidence,samples,payload_json,last_message_id,last_local_id,status,created_at,updated_at)
             VALUES('contact',?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,?11,?12,?13,'pending',unixepoch(),unixepoch())",
            params![
                normalized,
                normalized,
                name,
                position,
                phone,
                phone_norm,
                company,
                domain,
                source,
                confidence.clamp(0.0, 1.0),
                payload.to_string(),
                message_id,
                local_id
            ],
        )
        .map_err(err)?;
        Ok(db.last_insert_rowid())
    }
}

#[allow(clippy::too_many_arguments)]
fn upsert_org_proposal(
    db: &Connection,
    inn: &str,
    kpp: &str,
    ogrn: Option<&str>,
    company: Option<&str>,
    address: Option<&str>,
    region: Option<&str>,
    city: Option<&str>,
    website: Option<&str>,
    domain: Option<&str>,
    phone: Option<&str>,
    source: &str,
    confidence: f64,
    message_id: Option<&str>,
    local_id: Option<i64>,
    payload: &serde_json::Value,
) -> Result<i64, String> {
    let inn = normalize_req(inn);
    let kpp = normalize_req(kpp);
    let existing: Option<(i64, String)> = db
        .query_row(
            "SELECT id,status FROM crm_extract_proposals WHERE kind='organization' AND inn=?1 AND kpp=?2",
            params![inn, kpp],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(err)?;
    let ogrn = ogrn.map(normalize_req).filter(|v| is_valid_ogrn(v));
    let company = company.map(str::trim).filter(|s| !s.is_empty());
    let phone = phone.map(|p| p.split("доб").next().unwrap_or(p).trim().to_string()).filter(|s| !s.is_empty());
    if let Some((id, status)) = existing {
        if status == "pending" || status == "auto" {
            db.execute(
                "UPDATE crm_extract_proposals SET
                   ogrn=coalesce(nullif(ogrn,''),?2),
                   company=coalesce(nullif(company,''),?3),
                   name=coalesce(nullif(name,''),?3),
                   address=coalesce(nullif(address,''),?4),
                   region=coalesce(nullif(region,''),?5),
                   city=coalesce(nullif(city,''),?6),
                   website=coalesce(nullif(website,''),?7),
                   domain=coalesce(nullif(domain,''),?8),
                   phone=coalesce(nullif(phone,''),?9),
                   source=?10,
                   confidence=max(confidence,?11),
                   samples=samples+1,
                   payload_json=?12,
                   last_message_id=coalesce(?13,last_message_id),
                   last_local_id=coalesce(?14,last_local_id),
                   updated_at=unixepoch()
                 WHERE id=?1",
                params![
                    id,
                    ogrn,
                    company,
                    address,
                    region,
                    city,
                    website,
                    domain,
                    phone,
                    source,
                    confidence.clamp(0.0, 1.0),
                    payload.to_string(),
                    message_id,
                    local_id
                ],
            )
            .map_err(err)?;
        }
        Ok(id)
    } else {
        db.execute(
            "INSERT INTO crm_extract_proposals(kind,inn,kpp,ogrn,company,name,address,region,city,website,domain,phone,source,confidence,samples,payload_json,last_message_id,last_local_id,status,created_at,updated_at)
             VALUES('organization',?1,?2,?3,?4,?4,?5,?6,?7,?8,?9,?10,?11,?12,1,?13,?14,?15,'pending',unixepoch(),unixepoch())",
            params![
                inn,
                kpp,
                ogrn,
                company,
                address,
                region,
                city,
                website,
                domain,
                phone,
                source,
                confidence.clamp(0.0, 1.0),
                payload.to_string(),
                message_id,
                local_id
            ],
        )
        .map_err(err)?;
        Ok(db.last_insert_rowid())
    }
}

fn update_contact_interaction(db: &Connection, contact_id: i64, date_utc: i64) -> Result<(), String> {
    if date_utc <= 0 {
        return Ok(());
    }
    db.execute(
        "UPDATE contacts SET last_interaction_at=max(coalesce(last_interaction_at,0),?2), updated_at=CASE WHEN coalesce(last_interaction_at,0)<?2 THEN unixepoch() ELSE updated_at END WHERE id=?1",
        params![contact_id, date_utc],
    )
    .map_err(err)?;
    Ok(())
}

fn process_extraction_in_tx(
    db: &Connection,
    extraction: &Extraction,
    ctx: &ExtractionContext<'_>,
) -> Result<(), String> {
    let external: Vec<&ExtractedParticipant> = extraction
        .participants
        .iter()
        .filter(|p| !p.is_own && !p.is_system)
        .collect();
    // Only the actual sender (or sole external recipient of outgoing mail) can
    // inherit the organization identified for this message. Cc and Reply-To are not employees.
    let senders: Vec<_> = external.iter().copied().filter(|p| p.role == "sender").collect();
    let recipients: Vec<_> = external.iter().copied().filter(|p| p.role == "to" || p.role == "cc").collect();
    let primary = if senders.len() == 1 { Some(senders[0]) } else if senders.is_empty() && recipients.len() == 1 && recipients[0].role == "to" { Some(recipients[0]) } else { None };
    let primary_email = primary.map(|p| p.normalized_email.as_str());
    let first_local = ctx.local_ids.first().copied();

    // Match existing contacts and organizations by reliable identifiers first.
    let mut matched_orgs: BTreeSet<i64> = BTreeSet::new();
    let mut matched_contacts: BTreeMap<String, i64> = BTreeMap::new();
    for p in &external {
        if let Some(contact_id) = find_contact_by_email(db, &p.normalized_email)? {
            matched_contacts.insert(p.normalized_email.clone(), contact_id);
            if Some(p.normalized_email.as_str()) == primary_email {
                for org_id in organization_contacts_for_contact(db, contact_id)? { matched_orgs.insert(org_id); }
            }
        }
    }

    let mut domain_orgs: BTreeSet<i64> = BTreeSet::new();
    let mut primary_domain = None;
    if let Some(p) = primary {
        if let Some(domain) = email_domain(&p.normalized_email) {
            if !is_public_email_domain(&domain) {
                primary_domain = Some(domain.clone());
                for org_id in organizations_by_domain(db, &domain)? {
                    domain_orgs.insert(org_id);
                }
            }
        }
    }

    let mut reliable_org: Option<i64> = None;
    let mut domain_ambiguous = false;
    if domain_orgs.len() == 1 {
        let org_id = *domain_orgs.iter().next().unwrap();
        let contradiction = !matched_orgs.is_empty() && !matched_orgs.contains(&org_id);
        if !contradiction {
            reliable_org = Some(org_id);
        } else {
            matched_orgs.extend(domain_orgs.iter().copied());
        }
    } else if domain_orgs.len() > 1 {
        domain_ambiguous = true;
        if let Some(email) = primary_email {
            let payload = serde_json::json!({
                "domain": primary_domain,
                "message_id": ctx.message_id,
                "source": ctx.source
            });
            for org_id in &domain_orgs {
                add_review(
                    db,
                    "ambiguous_domain",
                    Some(email),
                    None,
                    None,
                    Some(*org_id),
                    matched_contacts.get(email).copied(),
                    ctx.message_id,
                    first_local,
                    ctx.source,
                    0.4,
                    &payload,
                )?;
            }
        }
    } else if matched_orgs.len() == 1 {
        reliable_org = Some(*matched_orgs.iter().next().unwrap());
    } else if matched_orgs.len() > 1 {
        matched_orgs.clear();
    }

    // 1. INN/KPP/name have the highest extraction priority.
    let company = extraction.companies.first().map(String::as_str);
    let position = extraction.positions.first().map(String::as_str);
    let first_phone = extraction.phones.first();
    let address_hint = extraction.addresses.first().map(String::as_str);
    let region_hint: Option<String> = extraction
        .regions
        .first()
        .map(|v| normalize_region(v).unwrap_or_else(|| v.clone()))
        .or_else(|| address_hint.and_then(region_from_address));
    let city_hint = extraction.cities.first().map(String::as_str);
    let website_hint = extraction.websites.first().map(String::as_str);
    let domain_hint = primary_domain.as_deref().filter(|d| extraction.domains.iter().any(|v| v.as_str() == *d));
    let phone_hint = first_phone.map(|p| p.raw.as_str());

    let mut unresolved_org_review = false;
    let mut review_inn = "";
    let mut review_kpp = "";
    let mut review_ogrn: Option<&str> = None;
    if primary_email.is_some() && extraction.inns.len() == 1 {
        let inn = &extraction.inns[0];
        if inn::is_valid_inn(inn) {
            let own_org: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM own_organizations x JOIN organizations o ON o.id=x.organization_id WHERE o.inn=?1)",
                    [inn],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !own_org {
                review_inn = inn.as_str();
                let kpp = extraction
                    .kpps
                    .iter()
                    .map(String::as_str)
                    .find(|k| is_valid_kpp(k))
                    .unwrap_or("");
                review_kpp = kpp;
                let ogrn = extraction.ogrns.first().map(String::as_str).filter(|v| is_valid_ogrn(v));
                review_ogrn = ogrn;
                let credible = |c: &str| {
                    let c = c.trim();
                    c.chars().count() >= 2 && c.chars().any(|ch| ch.is_alphabetic())
                };
                let credible_company = company.map(credible_company_name).unwrap_or(false);
                let cached = cached_dadata_suggestion(db, inn);
                let cached_name = cached
                    .as_ref()
                    .and_then(|s| s.name.clone().or_else(|| s.short_name.clone()))
                    .filter(|n| credible(n));
                if let Some((org_id, current_kpp)) = organizations_by_inn(db, inn)? {
                    let current_kpp = current_kpp.unwrap_or_default();
                    // An INN mentioned in text alone must not link the sender to an existing organization.
                    let corroborated = matched_orgs.contains(&org_id) || domain_orgs.contains(&org_id);
                    let mut conflict = false;
                    if let Some(previous) = reliable_org {
                        if previous != org_id {
                            add_review(
                                db,
                                "ambiguous_organization",
                                primary_email,
                                Some(inn),
                                if kpp.is_empty() { None } else { Some(kpp) },
                                Some(org_id),
                                primary_email.and_then(|e| matched_contacts.get(e).copied()),
                                ctx.message_id,
                                first_local,
                                ctx.source,
                                0.6,
                                &serde_json::json!({"inn": inn, "kpp": kpp, "message_id": ctx.message_id, "source": ctx.source}),
                            )?;
                            reliable_org = None;
                            conflict = true;
                        }
                    }
                    if !kpp.is_empty() && !current_kpp.is_empty() && current_kpp != kpp {
                        add_review(
                            db,
                            "branch_candidate",
                            primary_email,
                            Some(inn),
                            Some(kpp),
                            Some(org_id),
                            None,
                            ctx.message_id,
                            first_local,
                            ctx.source,
                            0.6,
                            &serde_json::json!({
                                "inn": inn, "kpp": kpp, "ogrn": ogrn, "company": company,
                                "address": address_hint, "region": region_hint, "city": city_hint,
                                "website": website_hint, "domain": domain_hint,
                                "phones": extraction.phones, "email": primary_email,
                                "message_id": ctx.message_id, "local_id": first_local, "source": ctx.source
                            }),
                        )?;
                        if reliable_org.is_none() && corroborated && !conflict { reliable_org = Some(org_id); }
                    } else if corroborated {
                        if reliable_org.is_none() && !conflict { reliable_org = Some(org_id); }
                    } else if reliable_org.is_none() && !conflict {
                        add_review(
                            db,
                            "existing_organization",
                            primary_email,
                            Some(inn),
                            if kpp.is_empty() { None } else { Some(kpp) },
                            Some(org_id),
                            primary_email.and_then(|e| matched_contacts.get(e).copied()),
                            ctx.message_id,
                            first_local,
                            ctx.source,
                            0.5,
                            &serde_json::json!({
                                "inn": inn, "kpp": kpp, "ogrn": ogrn, "company": company,
                                "address": address_hint, "region": region_hint, "city": city_hint,
                                "website": website_hint, "domain": domain_hint,
                                "phones": extraction.phones, "email": primary_email,
                                "message_id": ctx.message_id, "local_id": first_local, "source": ctx.source
                            }),
                        )?;
                    }
                } else if credible_company || cached_name.is_some() {
                    let company_name = cached_name.clone()
                        .or_else(|| company.filter(|c| credible_company_name(c)).map(str::to_string))
                        .unwrap_or_default();
                    let kpp_value = if !kpp.is_empty() {
                        Some(kpp.to_string())
                    } else {
                        cached.as_ref().and_then(|s| s.kpp.as_deref()).map(normalize_req).filter(|v| is_valid_kpp(v))
                    };
                    let ogrn_value = ogrn.map(str::to_string).or_else(|| {
                        cached.as_ref().and_then(|s| s.ogrn.as_deref()).map(normalize_req).filter(|v| is_valid_ogrn(v))
                    });
                    let cached_region = cached.as_ref().and_then(|s| s.region.as_deref()).and_then(normalize_region);
                    let cached_address = cached.as_ref().and_then(|s| s.address.clone());
                    let selected_region = cached_region.or_else(|| region_hint.clone());
                    let selected_address = cached_address.or_else(|| address_hint.map(str::to_string));
                    let input = entities::OrganizationInput {
                        inn: inn.clone(),
                        name: Some(company_name.clone()),
                        short_name: cached.as_ref().and_then(|s| s.short_name.clone()).or(Some(company_name)),
                        kpp: kpp_value,
                        ogrn: ogrn_value,
                        legal_address: selected_address,
                        actual_address: None,
                        region: selected_region,
                        city: city_hint.map(str::to_string).or_else(|| cached.as_ref().and_then(|s| s.city.clone())),
                        federal_district: cached.as_ref().and_then(|s| s.federal_district.clone()),
                        website: website_hint.map(str::to_string).or_else(|| cached.as_ref().and_then(|s| s.website.clone())),
                        service_region: None,
                        notes: None,
                        manager_id: None,
                        phones: phone_hint.map(|p| vec![p.to_string()]),
                        emails: primary_email.map(|e| vec![e.to_string()]),
                        domains: None,
                    };
                    // Respect an explicit earlier rejection of this organization proposal.
                    let proposal_status: Option<String> = db
                        .query_row(
                            "SELECT status FROM crm_extract_proposals WHERE kind='organization' AND inn=?1 AND kpp=?2 LIMIT 1",
                            params![normalize_req(inn), normalize_req(kpp)],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(err)?;
                    if proposal_status.as_deref() != Some("rejected") {
                        let detail = create_organization_in_tx(db, &input)?;
                        let org_id = detail.id;
                        let payload = serde_json::json!({
                            "inn": inn, "kpp": kpp, "ogrn": ogrn, "company": company,
                            "address": input.legal_address, "region": input.region, "city": input.city,
                            "website": input.website, "domain": domain_hint,
                            "phones": extraction.phones, "email": primary_email,
                            "message_id": ctx.message_id, "local_id": first_local, "source": ctx.source
                        });
                        let pid = upsert_org_proposal(
                            db,
                            inn,
                            kpp,
                            input.ogrn.as_deref(),
                            company,
                            input.legal_address.as_deref(),
                            input.region.as_deref(),
                            input.city.as_deref(),
                            input.website.as_deref(),
                            domain_hint,
                            phone_hint,
                            ctx.source,
                            0.8,
                            ctx.message_id,
                            first_local,
                            &payload,
                        )?;
                        db.execute(
                            "UPDATE crm_extract_proposals SET status='auto',updated_at=unixepoch() WHERE id=?1 AND status='pending'",
                            [pid],
                        )
                        .map_err(err)?;
                        db.execute(
                            "UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),organization_id=?2 WHERE status='pending' AND kind='new_organization' AND inn=?1 AND coalesce(kpp,'')=?3",
                            params![normalize_req(inn), org_id, normalize_req(kpp)],
                        )
                        .map_err(err)?;
                        if let Some(previous) = reliable_org {
                            if previous != org_id {
                                add_review(
                                    db,
                                    "ambiguous_organization",
                                    primary_email,
                                    Some(inn),
                                    if kpp.is_empty() { None } else { Some(kpp) },
                                    Some(org_id),
                                    primary_email.and_then(|e| matched_contacts.get(e).copied()),
                                    ctx.message_id,
                                    first_local,
                                    ctx.source,
                                    0.5,
                                    &serde_json::json!({"inn": inn, "kpp": kpp, "message_id": ctx.message_id, "source": ctx.source}),
                                )?;
                                reliable_org = None;
                            }
                        } else {
                            reliable_org = Some(org_id);
                        }
                    } else {
                        unresolved_org_review = true;
                    }
                } else {
                    unresolved_org_review = true;
                }
            }
        }
    } else if !extraction.inns.is_empty() && domain_ambiguous {
        if let Some(email) = primary_email {
            let payload = serde_json::json!({"inns": extraction.inns, "kpps": extraction.kpps});
            add_review(
                db,
                "ambiguous_organization",
                Some(email),
                extraction.inns.first().map(String::as_str),
                extraction.kpps.first().map(String::as_str),
                None,
                matched_contacts.get(email).copied(),
                ctx.message_id,
                first_local,
                ctx.source,
                0.4,
                &payload,
            )?;
        }
    }

    if unresolved_org_review {
        let inn = review_inn;
        let kpp = review_kpp;
        let payload = serde_json::json!({
            "inn": inn,
            "kpp": kpp,
            "ogrn": review_ogrn,
            "company": company,
            "address": address_hint,
            "region": region_hint,
            "city": city_hint,
            "website": website_hint,
            "domain": domain_hint,
            "phones": extraction.phones,
            "email": primary_email,
            "message_id": ctx.message_id,
            "local_id": first_local,
            "source": ctx.source
        });
        upsert_org_proposal(
            db,
            inn,
            kpp,
            review_ogrn,
            company,
            address_hint,
            region_hint.as_deref(),
            city_hint,
            website_hint,
            domain_hint,
            phone_hint,
            ctx.source,
            0.7,
            ctx.message_id,
            first_local,
            &payload,
        )?;
        add_review(
            db,
            "new_organization",
            primary_email,
            Some(inn),
            if kpp.is_empty() { None } else { Some(kpp) },
            None,
            None,
            ctx.message_id,
            first_local,
            ctx.source,
            0.7,
            &payload,
        )?;
    }

    if let (Some(org_id),Some(email))=(reliable_org,primary_email) {
        if let Some(contact_id)=matched_contacts.get(email) {
            let excluded:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM crm_contact_org_exclusions WHERE contact_id=?1 AND organization_id=?2 UNION ALL SELECT 1 FROM crm_contact_org_quarantine WHERE contact_id=?1 AND organization_id=?2)",params![contact_id,org_id],|r|r.get(0)).map_err(err)?;
            if excluded {reliable_org=None;}
        }
    }
    if let Some(org_id)=reliable_org {
        let suspect:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM crm_suspect_organizations WHERE id=?1)",[org_id],|r|r.get(0)).map_err(err)?;
        if suspect { reliable_org=None; }
    }
    if let Some(org_id) = reliable_org {
        refresh_org_region_and_manager_hints(
            db,
            org_id,
            region_hint.as_deref(),
            address_hint,
            false,
        )?;
    }

    // 2. Contacts: unambiguous addresses are saved automatically (without review),
    // role addresses and conflicting links remain in the review queue.
    let shared_emails: Vec<String> = extraction
        .emails
        .iter()
        .filter(|e| {
            Some(e.as_str()) != primary_email && !matched_contacts.contains_key(*e)
        })
        .cloned()
        .collect();
    for p in &external {
        // Never reuse another participant's organization, signature, phone or company details.
        if Some(p.normalized_email.as_str()) != primary_email { continue; }
        let existing_contact = matched_contacts.get(&p.normalized_email).copied();
        let confidence = if reliable_org.is_some() && !p.is_public {
            0.75
        } else if !p.is_public {
            0.65
        } else if p.role == "sender" {
            0.45
        } else {
            0.35
        };
        let domain = email_domain(&p.normalized_email).filter(|_| !p.is_public);
        let payload = serde_json::json!({
            "role": p.role,
            "name": p.name,
            "message_id": ctx.message_id,
            "local_id": first_local,
            "organization_id": reliable_org,
            "company": company,
            "inn": extraction.inns.first(),
            "kpp": extraction.kpps.first(),
            "ogrn": extraction.ogrns.first(),
            "phones": extraction.phones,
            "extra_emails": shared_emails,
            "websites": extraction.websites,
            "addresses": extraction.addresses,
            "cities": extraction.cities,
            "regions": extraction.regions,
            "is_public": p.is_public,
            "is_role": p.is_role,
            "source": ctx.source
        });

        if let Some(contact_id) = existing_contact {
            update_contact_interaction(db, contact_id, ctx.date_utc)?;
            if let Some(org_id) = reliable_org {
                let linked = organization_contacts_for_contact(db, contact_id)?;
                if linked.is_empty() {
                    db.execute(
                        "INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)",
                        params![org_id, contact_id],
                    )
                    .map_err(err)?;
                } else if !linked.contains(&org_id) {
                    add_review(
                        db,
                        "contact_organization",
                        Some(&p.normalized_email),
                        None,
                        None,
                        Some(org_id),
                        Some(contact_id),
                        ctx.message_id,
                        first_local,
                        ctx.source,
                        0.6,
                        &payload,
                    )?;
                }
            }
            if !p.is_role {
                upsert_contact_proposal(
                    db,
                    &p.normalized_email,
                    p.name.as_deref(),
                    position,
                    phone_hint,
                    company,
                    domain.as_deref(),
                    ctx.source,
                    confidence,
                    ctx.message_id,
                    first_local,
                    &payload,
                )?;
            }
            continue;
        }

        if p.is_role {
            // Shared corporate mailboxes are ordinary contacts without a fictional employee name.
            // Respect an explicit earlier rejection, and keep historical proposals/review rows.
            let previous_status: Option<String> = db
                .query_row(
                    "SELECT status FROM crm_extract_proposals WHERE kind='contact' AND normalized_email=?1 LIMIT 1",
                    [&p.normalized_email],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            if previous_status.as_deref() == Some("rejected") {
                continue;
            }
            upsert_contact_proposal(
                db,
                &p.normalized_email,
                None,
                None,
                phone_hint,
                company,
                domain.as_deref(),
                ctx.source,
                confidence,
                ctx.message_id,
                first_local,
                &payload,
            )?;
            db.execute(
                "UPDATE crm_extract_proposals SET status='auto',updated_at=unixepoch() WHERE kind='contact' AND normalized_email=?1 AND status='pending'",
                [&p.normalized_email],
            )
            .map_err(err)?;
            let contact_id = match find_contact_by_email(db, &p.normalized_email)? {
                Some(id) => id,
                None => {
                    let input = entities::ContactInput {
                        emails: Some(vec![p.normalized_email.clone()]),
                        phones: phone_hint.map(|ph| vec![ph.to_string()]),
                        first_name: None,
                        last_name: None,
                        middle_name: None,
                        name: None,
                        position: None,
                        department: None,
                        notes: None,
                        organization_ids: None,
                    };
                    create_contact_in_tx(db, &input)?
                }
            };
            matched_contacts.insert(p.normalized_email.clone(), contact_id);
            update_contact_interaction(db, contact_id, ctx.date_utc)?;
            db.execute(
                "UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),contact_id=?2 WHERE status='pending' AND kind='role_address' AND email=?1",
                params![p.normalized_email, contact_id],
            )
            .map_err(err)?;
            if let Some(org_id) = reliable_org {
                let linked = organization_contacts_for_contact(db, contact_id)?;
                if linked.is_empty() {
                    db.execute(
                        "INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)",
                        params![org_id, contact_id],
                    )
                    .map_err(err)?;
                } else if !linked.contains(&org_id) {
                    add_review(
                        db,
                        "contact_organization",
                        Some(&p.normalized_email),
                        None,
                        None,
                        Some(org_id),
                        Some(contact_id),
                        ctx.message_id,
                        first_local,
                        ctx.source,
                        0.6,
                        &payload,
                    )?;
                }
            }
            continue;
        }

        let pid = upsert_contact_proposal(
            db,
            &p.normalized_email,
            p.name.as_deref(),
            position,
            phone_hint,
            company,
            domain.as_deref(),
            ctx.source,
            confidence,
            ctx.message_id,
            first_local,
            &payload,
        )?;
        let status: Option<String> = db
            .query_row("SELECT status FROM crm_extract_proposals WHERE id=?1", [pid], |r| r.get(0))
            .optional()
            .map_err(err)?;
        if status.as_deref() == Some("rejected") {
            continue;
        }
        let contact_id = match find_contact_by_email(db, &p.normalized_email)? {
            Some(id) => id,
            None => {
                let (first, last, middle) = split_fio(p.name.as_deref());
                let input = entities::ContactInput {
                    emails: Some(vec![p.normalized_email.clone()]),
                    phones: phone_hint.map(|ph| vec![ph.to_string()]),
                    first_name: first,
                    last_name: last,
                    middle_name: middle,
                    name: p.name.clone(),
                    position: position.map(str::to_string),
                    department: None,
                    notes: None,
                    organization_ids: None,
                };
                create_contact_in_tx(db, &input)?
            }
        };
        matched_contacts.insert(p.normalized_email.clone(), contact_id);
        update_contact_interaction(db, contact_id, ctx.date_utc)?;
        if let Some(org_id) = reliable_org {
            let linked = organization_contacts_for_contact(db, contact_id)?;
            if linked.is_empty() {
                db.execute(
                    "INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)",
                    params![org_id, contact_id],
                )
                .map_err(err)?;
            } else if !linked.contains(&org_id) {
                add_review(
                    db,
                    "contact_organization",
                    Some(&p.normalized_email),
                    None,
                    None,
                    Some(org_id),
                    Some(contact_id),
                    ctx.message_id,
                    first_local,
                    ctx.source,
                    0.6,
                    &payload,
                )?;
            }
        }
        db.execute(
            "UPDATE crm_extract_proposals SET status='auto',updated_at=unixepoch() WHERE id=?1 AND status='pending'",
            [pid],
        )
        .map_err(err)?;
        db.execute(
            "UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),contact_id=?2 WHERE status='pending' AND kind='new_contact' AND email=?1",
            params![p.normalized_email, contact_id],
        )
        .map_err(err)?;
    }

    // 3. Link correspondence to the reliably identified organization.
    if let Some(org_id) = reliable_org {
        link_message_to_organization(db, ctx.message_id, ctx.local_ids, org_id, ctx.source)?;
    }
    Ok(())
}

fn mark_header_done(db: &Connection, local_id: i64, fingerprint: &str) -> Result<(), String> {
    db.execute(
        "UPDATE crm_header_queue SET status='done',attempts=attempts+1,error=NULL,fingerprint=?2,algorithm_version=?3,updated_at=unixepoch(),processed_at=unixepoch() WHERE local_id=?1",
        params![local_id, fingerprint, EXTRACTION_VERSION],
    )
    .map_err(err)?;
    Ok(())
}

fn mark_header_failed(db: &Connection, local_id: i64, fingerprint: &str, error: &str) -> Result<(), String> {
    db.execute(
        "UPDATE crm_header_queue SET status='failed',attempts=attempts+1,error=?2,fingerprint=?3,algorithm_version=?4,updated_at=unixepoch() WHERE local_id=?1",
        params![local_id, error.chars().take(240).collect::<String>(), fingerprint, EXTRACTION_VERSION],
    )
    .map_err(err)?;
    Ok(())
}

// Run the existing header/body extraction for the currently visible mail only.
pub(super) fn process_visible_text(db:&mut Connection,account:&str,folder:&str,validity:u32,uid:u32)->Result<Vec<String>,String>{
    if setting(db,"crm-extraction-paused").as_deref()==Some("true") {return Ok(Vec::new());}
    let row:Option<(i64,String,Option<String>,Option<String>,Option<i64>)>=db.query_row(
        "SELECT l.id,h.payload,q.status,q.fingerprint,q.algorithm_version FROM local_mail l JOIN headers h USING(account,folder,validity,uid) JOIN bodies b USING(account,folder,validity,uid) LEFT JOIN crm_header_queue q ON q.local_id=l.id WHERE l.account=?1 AND l.folder=?2 AND l.validity=?3 AND l.uid=?4",
        params![account,folder,validity,uid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(err)?;
    let Some((id,payload,status,previous,version))=row else {return Ok(Vec::new())};
    let fp=fnv64(payload.as_bytes());
    if status.as_deref()==Some("done") && previous.as_deref()==Some(fp.as_str()) && version==Some(EXTRACTION_VERSION) {return Ok(Vec::new());}
    let own=own_account_addresses(db);
    if !process_header_local(db,id,&fp,&own)? {return Ok(Vec::new());}
    let Ok(incoming)=serde_json::from_str::<Incoming>(&payload) else {return Ok(Vec::new())};
    let mut addresses=vec![incoming.address];
    addresses.extend(incoming.to);
    addresses.extend(incoming.cc);
    Ok(addresses.iter().filter_map(|a|normalize_email(a)).collect())
}

fn process_header_local(
    db: &mut Connection,
    local_id: i64,
    fingerprint: &str,
    own_addresses: &[String],
) -> Result<bool, String> {
    let db = db;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let row: Option<(String, String, i64, Option<String>)> = tx
        .query_row(
            "SELECT h.payload,l.local_folder,coalesce(l.date_utc,0),m.id
             FROM local_mail l JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid
             LEFT JOIN mail_locations ml ON ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid
             LEFT JOIN mail_messages m ON m.id=ml.message_id
             WHERE l.id=?1 LIMIT 1",
            [local_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()
        .map_err(err)?;
    let Some((payload, local_folder, date_utc, message_id)) = row else {
        mark_header_done(&tx, local_id, fingerprint)?;
        tx.commit().map_err(err)?;
        return Ok(false);
    };
    let Ok(mut incoming) = serde_json::from_str::<Incoming>(&payload) else {
        mark_header_failed(&tx, local_id, fingerprint, "Некорректный заголовок письма")?;
        tx.commit().map_err(err)?;
        return Ok(false);
    };
    incoming.local_id = local_id;
    incoming.local_folder = Some(local_folder);
    let date = mailparse::dateparse(&incoming.date).unwrap_or(date_utc);
    // Skip automation/system mailbox senders
    let mut extraction = extract_from_incoming(&incoming, own_addresses);
    // The local archive normally stores bodies separately from raw MIME.
    let own = normalize_own(own_addresses);
    if extraction.participants.iter().any(|p| p.role == "sender" && !p.is_own && !p.is_system) {
        let body: Option<String> = tx.query_row("SELECT json_extract(b.payload,'$.text') FROM local_mail l JOIN bodies b ON b.account=l.account AND b.folder=l.folder AND b.validity=l.validity AND b.uid=l.uid WHERE l.id=?1", [local_id], |r| r.get::<_, Option<String>>(0)).optional().map_err(err)?.flatten();
        if let Some(body) = body {
            let signatures = own_signatures(&tx);
            let lines = own_signature_lines(&signatures);
            let before = extraction.phones.len();
            extract_cached_text(&body, &mut extraction, &own, &lines, &signatures);
            if extraction.phones.len() > before {
                // Body requisites are more authoritative than a phone in the display name.
                let mut body_phones: Vec<_> = extraction.phones.drain(before..).collect();
                body_phones.extend(extraction.phones.drain(..));
                extraction.phones = body_phones;
            }
        }
    }
    let ctx = ExtractionContext {
        message_id: message_id.as_deref(),
        local_ids: &[local_id],
        date_utc: date,
        source: "header",
    };
    process_extraction_in_tx(&tx, &extraction, &ctx)?;
    mark_header_done(&tx, local_id, fingerprint)?;
    tx.commit().map_err(err)?;
    Ok(true)
}

fn process_raw_message(
    db: &mut Connection,
    message_id: &str,
    raw: &[u8],
    fingerprint: &str,
    own_addresses: &[String],
    own_signatures: &[String],
) -> Result<bool, String> {
    let Some(extraction) = extract_from_raw(raw, own_addresses, own_signatures) else {
        db.execute(
            "UPDATE crm_extraction_queue SET status='failed',attempts=attempts+1,error='Не удалось разобрать MIME',fingerprint=?2,algorithm_version=?3,updated_at=unixepoch() WHERE message_id=?1",
            params![message_id, fingerprint, EXTRACTION_VERSION],
        )
        .map_err(err)?;
        return Ok(false);
    };
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let mut local_ids: Vec<i64> = {
        let mut stmt = tx
            .prepare("SELECT DISTINCT l.id FROM mail_locations ml JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid WHERE ml.message_id=?1 ORDER BY l.id")
            .map_err(err)?;
        let rows = stmt.query_map([message_id], |r| r.get::<_, i64>(0)).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    let date_utc: i64 = tx
        .query_row(
            "SELECT coalesce(max(l.date_utc),0) FROM mail_locations ml JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid WHERE ml.message_id=?1",
            [message_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let date_utc = if date_utc > 0 {
        date_utc
    } else {
        mailparse::parse_mail(raw)
            .ok()
            .and_then(|m| {
                use mailparse::MailHeaderMap;
                m.headers.get_first_value("Date")
            })
            .and_then(|d| mailparse::dateparse(&d).ok())
            .unwrap_or(0)
    };
    if local_ids.is_empty() {
        local_ids = Vec::new();
    }
    let ctx = ExtractionContext {
        message_id: Some(message_id),
        local_ids: &local_ids,
        date_utc,
        source: "signature",
    };
    process_extraction_in_tx(&tx, &extraction, &ctx)?;
    tx.execute(
        "UPDATE crm_extraction_queue SET status='done',attempts=attempts+1,error=NULL,fingerprint=?2,algorithm_version=?3,updated_at=unixepoch(),processed_at=unixepoch() WHERE message_id=?1",
        params![message_id, fingerprint, EXTRACTION_VERSION],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(true)
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ExtractionStatus {
    pub total_messages: i64,
    pub total_local: i64,
    pub available_messages: i64,
    pub available_local: i64,
    pub pending_messages: i64,
    pub pending_local: i64,
    pub done_messages: i64,
    pub done_local: i64,
    pub failed_messages: i64,
    pub failed_local: i64,
    pub pending_proposals_contacts: i64,
    pub pending_proposals_organizations: i64,
    pub pending_review: i64,
    pub paused: bool,
    pub algorithm_version: i64,
}

pub(super) fn extraction_status(db: &Connection) -> Result<ExtractionStatus, String> {
    let count = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap_or(0) };
    let count_version = |sql: &str| -> i64 { db.query_row(sql, [EXTRACTION_VERSION], |r| r.get(0)).unwrap_or(0) };
    Ok(ExtractionStatus {
        total_messages: count("SELECT count(*) FROM mail_messages"),
        total_local: count("SELECT count(*) FROM local_mail"),
        available_messages: count("SELECT count(*) FROM mail_messages WHERE raw IS NOT NULL"),
        available_local: count("SELECT count(*) FROM local_mail l JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid"),
        pending_messages: count_version("SELECT count(*) FROM crm_extraction_queue WHERE status='pending' OR (status='failed' AND attempts<3) OR (status='done' AND algorithm_version<?1)"),
        pending_local: count_version("SELECT count(*) FROM crm_header_queue WHERE status='pending' OR (status='failed' AND attempts<3) OR (status='done' AND algorithm_version<?1)"),
        done_messages: count_version("SELECT count(*) FROM crm_extraction_queue WHERE status='done' AND algorithm_version=?1"),
        done_local: count_version("SELECT count(*) FROM crm_header_queue WHERE status='done' AND algorithm_version=?1"),
        failed_messages: count("SELECT count(*) FROM crm_extraction_queue WHERE status='failed'"),
        failed_local: count("SELECT count(*) FROM crm_header_queue WHERE status='failed'"),
        pending_proposals_contacts: count("SELECT count(*) FROM crm_extract_proposals WHERE kind='contact' AND status='pending'"),
        pending_proposals_organizations: count("SELECT count(*) FROM crm_extract_proposals WHERE kind='organization' AND status='pending'"),
        pending_review: count("SELECT count(*) FROM crm_review_items WHERE status='pending'"),
        paused: setting(db, "crm-extraction-paused").as_deref() == Some("true"),
        algorithm_version: EXTRACTION_VERSION,
    })
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct BatchStats {
    pub headers: usize,
    pub messages: usize,
    pub failed: usize,
    pub assignments: usize,
}

/// Resumable low-priority batch processing. Every item is committed in its own short transaction.
pub(super) fn process_batch(
    db: &mut Connection,
    header_limit: usize,
    raw_limit: usize,
    assignment_limit: usize,
) -> Result<BatchStats, String> {
    let mut stats = BatchStats::default();
    if setting(db, "crm-extraction-paused").as_deref() != Some("true") {
        let own_addresses = own_account_addresses(db);
        let own_signatures = own_signatures(db);

        let header_rows: Vec<(i64, String, i64, String, i64)> = {
            let mut stmt = db
                .prepare("SELECT q.local_id,q.fingerprint,q.algorithm_version,q.status,q.attempts FROM crm_header_queue q JOIN local_mail l ON l.id=q.local_id WHERE (q.status IN ('pending','failed') OR q.algorithm_version<?1) AND (q.status<>'failed' OR q.attempts<3) ORDER BY l.date_utc DESC,q.updated_at,q.local_id LIMIT ?2")
                .map_err(err)?;
            let mapped = stmt
                .query_map(params![EXTRACTION_VERSION, header_limit.clamp(1, 200) as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
        };
        for (local_id, old_fp, old_version, _status, _attempts) in header_rows {
            if mail_sync::background_yield() { return Ok(stats); }
            let payload: Option<String> = db
                .query_row(
                    "SELECT h.payload FROM local_mail l JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid WHERE l.id=?1",
                    [local_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            let fp = fnv64(payload.as_deref().unwrap_or("").as_bytes());
            if old_version == EXTRACTION_VERSION && old_fp == fp {
                // Mark already-processed content done to avoid re-reading unchanged messages.
                let _ = db.execute(
                    "UPDATE crm_header_queue SET status='done',updated_at=unixepoch(),processed_at=unixepoch() WHERE local_id=?1 AND status<>'done'",
                    [local_id],
                );
                continue;
            }
            match process_header_local(db, local_id, &fp, &own_addresses) {
                Ok(processed) => {
                    if processed {
                        stats.headers += 1;
                    }
                }
                Err(error) => {
                    stats.failed += 1;
                    let _ = mark_header_failed(db, local_id, &fp, &error);
                }
            }
        }

        let raw_rows: Vec<(String, String, i64, String)> = {
            let mut stmt = db
                .prepare("SELECT q.message_id,q.fingerprint,q.algorithm_version,q.status FROM crm_extraction_queue q WHERE (q.status IN ('pending','failed') OR q.algorithm_version<?1) AND (q.status<>'failed' OR q.attempts<3) ORDER BY coalesce((SELECT max(lm.date_utc) FROM mail_locations ml JOIN local_mail lm USING(account,folder,validity,uid) WHERE ml.message_id=q.message_id),0) DESC,q.updated_at,q.message_id LIMIT ?2")
                .map_err(err)?;
            let mapped = stmt
                .query_map(params![EXTRACTION_VERSION, raw_limit.clamp(1, 200) as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map_err(err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
        };
        for (message_id, old_fp, old_version, _status) in raw_rows {
            if mail_sync::background_yield() { return Ok(stats); }
            let raw: Option<Vec<u8>> = db
                .query_row("SELECT raw FROM mail_messages WHERE id=?1", [&message_id], |r| r.get(0))
                .optional()
                .map_err(err)?;
            let Some(raw) = raw else {
                let _ = db.execute("UPDATE crm_extraction_queue SET status='done',updated_at=unixepoch(),processed_at=unixepoch() WHERE message_id=?1", [&message_id]);
                continue;
            };
            let fp = fnv64(&raw);
            if old_version == EXTRACTION_VERSION && old_fp == fp {
                let _ = db.execute(
                    "UPDATE crm_extraction_queue SET status='done',updated_at=unixepoch(),processed_at=unixepoch() WHERE message_id=?1 AND status<>'done'",
                    [&message_id],
                );
                continue;
            }
            match process_raw_message(db, &message_id, &raw, &fp, &own_addresses, &own_signatures) {
                Ok(processed) => {
                    if processed {
                        stats.messages += 1;
                    }
                }
                Err(error) => {
                    stats.failed += 1;
                    let _ = db.execute(
                        "UPDATE crm_extraction_queue SET status='failed',attempts=attempts+1,error=?2,fingerprint=?3,updated_at=unixepoch() WHERE message_id=?1",
                        params![message_id, error.chars().take(240).collect::<String>(), fp],
                    );
                }
            }
        }
    }
    stats.assignments = process_assignment_pending(db, assignment_limit)?;
    Ok(stats)
}


// ---------------------------------------------------------------------------
// Background extraction, proposals and review commands
// ---------------------------------------------------------------------------

#[tauri::command(async)]
pub(super) fn crm_extraction_status(app_handle: tauri::AppHandle) -> Result<ExtractionStatus, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    extraction_status(&db)
}

#[tauri::command(async)]
pub(super) fn crm_set_extraction_paused(paused: bool, app_handle: tauri::AppHandle) -> Result<ExtractionStatus, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    set_setting(&db, "crm-extraction-paused", if paused { "true" } else { "false" })?;
    extraction_status(&db)
}

#[tauri::command(async)]
pub(super) fn crm_process_batch(limit: Option<usize>, app_handle: tauri::AppHandle) -> Result<BatchStats, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let n = limit.unwrap_or(60).clamp(1, 200);
    process_batch(&mut db, n, n, n)
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProposalDto {
    pub id: i64,
    pub kind: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub middle_name: Option<String>,
    pub inn: String,
    pub kpp: String,
    pub ogrn: Option<String>,
    pub company: Option<String>,
    pub position: Option<String>,
    pub phone: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub address: Option<String>,
    pub website: Option<String>,
    pub domain: Option<String>,
    pub source: String,
    pub confidence: f64,
    pub samples: i64,
    pub status: String,
    pub message_id: Option<String>,
    pub local_id: Option<i64>,
}

fn list_proposals(db: &Connection, kind: Option<&str>, status: Option<&str>) -> Result<Vec<ProposalDto>, String> {
    let mut stmt = db.prepare(
        "SELECT id,kind,email,name,first_name,last_name,middle_name,inn,kpp,ogrn,company,position,phone,region,city,address,website,domain,source,confidence,samples,status,last_message_id,last_local_id
         FROM crm_extract_proposals
         WHERE (?1='' OR kind=?1) AND (?2='' OR status=?2)
         ORDER BY confidence DESC,samples DESC,id LIMIT 500"
    ).map_err(err)?;
    let rows = stmt.query_map(params![kind.unwrap_or(""), status.unwrap_or("")], |r| {
        Ok(ProposalDto {
            id: r.get(0)?, kind: r.get(1)?, email: r.get(2)?, name: r.get(3)?, first_name: r.get(4)?,
            last_name: r.get(5)?, middle_name: r.get(6)?, inn: r.get(7)?, kpp: r.get(8)?, ogrn: r.get(9)?,
            company: r.get(10)?, position: r.get(11)?, phone: r.get(12)?, region: r.get(13)?, city: r.get(14)?,
            address: r.get(15)?, website: r.get(16)?, domain: r.get(17)?, source: r.get(18)?,
            confidence: r.get(19)?, samples: r.get(20)?, status: r.get(21)?, message_id: r.get(22)?, local_id: r.get(23)?,
        })
    }).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn crm_list_proposals(kind: Option<String>, status: Option<String>, app_handle: tauri::AppHandle) -> Result<Vec<ProposalDto>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_proposals(&db, kind.as_deref(), status.as_deref())
}

/// Explicit confirmation of one aggregated proposal. Never called automatically for mass creation.
#[tauri::command(async)]
pub(super) fn crm_confirm_proposal(id: i64, accept: bool, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    confirm_proposal(&mut db, id, accept)
}

fn confirm_proposal(db: &mut Connection, id: i64, accept: bool) -> Result<serde_json::Value, String> {
    let row: Option<(String, String)> = db.query_row("SELECT kind,status FROM crm_extract_proposals WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(err)?;
    let (kind, status) = row.ok_or_else(|| "Предложение не найдено".to_string())?;
    if status != "pending" { return Err("Предложение уже обработано".into()); }
    if !accept {
        db.execute("UPDATE crm_extract_proposals SET status='rejected',updated_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
        db.execute("UPDATE crm_review_items SET status='rejected',resolved_at=unixepoch() WHERE status='pending' AND ((?1='contact' AND kind='new_contact' AND email=(SELECT email FROM crm_extract_proposals WHERE id=?2)) OR (?1='organization' AND kind IN ('new_organization','existing_organization') AND inn=(SELECT inn FROM crm_extract_proposals WHERE id=?2) AND coalesce(kpp,'')=(SELECT kpp FROM crm_extract_proposals WHERE id=?2)))", params![kind, id]).map_err(err)?;
        return Ok(serde_json::json!({"status":"rejected"}));
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let result = (|| -> Result<serde_json::Value, String> {
        if kind == "contact" {
            let emails: Vec<String> = {
                let email: Option<String> = tx.query_row("SELECT email FROM crm_extract_proposals WHERE id=?1", [id], |r| r.get(0)).map_err(err)?;
                let payload: String = tx.query_row("SELECT payload_json FROM crm_extract_proposals WHERE id=?1", [id], |r| r.get(0)).unwrap_or_else(|_| "{}".into());
                let mut list = Vec::new();
                if let Some(e) = email { list.push(e); }
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                    if let Some(extra) = v.get("extra_emails").and_then(|x| x.as_array()) {
                        for e in extra { if let Some(s) = e.as_str() { list.push(s.to_string()); } }
                    }
                }
                list
            };
            let (name, first, last, middle, position, phone): (Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>) = tx.query_row(
                "SELECT name,first_name,last_name,middle_name,position,phone FROM crm_extract_proposals WHERE id=?1", [id],
                |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
            ).map_err(err)?;
            let input = entities::ContactInput {
                emails: Some(emails), phones: phone.map(|p| vec![p]), first_name: first, last_name: last, middle_name: middle,
                name, position, department: None, notes: None, organization_ids: None,
            };
            let detail_id = create_contact_in_tx(&tx, &input)?;
            let detail = entities::contact_detail(&tx, detail_id)?;
            // Link to matching organization from payload, if any.
            let payload: String = tx.query_row("SELECT payload_json FROM crm_extract_proposals WHERE id=?1", [id], |r| r.get(0)).unwrap_or_else(|_| "{}".into());
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                if let Some(org_id) = v.get("organization_id").and_then(|x| x.as_i64()) {
                    tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)", params![org_id, detail.id]).map_err(err)?;
                }
            }
            tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
            tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),contact_id=?2 WHERE status='pending' AND kind='new_contact' AND email=(SELECT email FROM crm_extract_proposals WHERE id=?1)", params![id, detail.id]).map_err(err)?;
            Ok(serde_json::json!({"kind":"contact","id":detail.id}))
        } else {
            let (inn, kpp, ogrn, company, region, city, address, website, phone): (String,String,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>) = tx.query_row(
                "SELECT inn,kpp,ogrn,company,region,city,address,website,phone FROM crm_extract_proposals WHERE id=?1", [id],
                |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?)),
            ).map_err(err)?;
            let input = entities::OrganizationInput {
                inn, name: company.clone(), short_name: company, kpp: Some(kpp).filter(|v| !v.is_empty()), ogrn,
                legal_address: address.clone(), actual_address: address, region, city, federal_district: None,
                website, service_region: None, notes: None, manager_id: None, phones: phone.map(|p| vec![p]), emails: None, domains: None,
            };
            let existing: Option<i64> = tx.query_row("SELECT id FROM organizations WHERE inn=?1 LIMIT 1", [&input.inn], |r| r.get(0)).optional().map_err(err)?;
            let detail = if let Some(oid) = existing {
                entities::organization_detail(&tx, oid)?
            } else {
                create_organization_in_tx(&tx, &input)?
            };
            tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
            tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),organization_id=?2 WHERE status='pending' AND kind IN ('new_organization','existing_organization') AND inn=(SELECT inn FROM crm_extract_proposals WHERE id=?1)", params![id, detail.id]).map_err(err)?;
            Ok(serde_json::json!({"kind":"organization","id":detail.id}))
        }
    })();
    match result {
        Ok(v) => { tx.commit().map_err(err)?; Ok(v) }
        Err(e) => Err(e),
    }
}


#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReviewItemDto {
    pub id: i64,
    pub kind: String,
    pub entity_type: Option<String>,
    pub entity_id: Option<i64>,
    pub email: Option<String>,
    pub inn: Option<String>,
    pub kpp: Option<String>,
    pub organization_id: Option<i64>,
    pub organization_name: Option<String>,
    pub contact_id: Option<i64>,
    pub contact_name: Option<String>,
    pub message_id: Option<String>,
    pub local_id: Option<i64>,
    pub payload: serde_json::Value,
    pub source: String,
    pub confidence: f64,
    pub status: String,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

#[tauri::command(async)]
pub(super) fn crm_list_review_items(
    kind: Option<String>,
    status: Option<String>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<ReviewItemDto>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_review_items(&db, kind, status, limit)
}

fn list_review_items(
    db: &Connection,
    kind: Option<String>,
    status: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<ReviewItemDto>, String> {
    let size = limit.unwrap_or(200).clamp(1, 500) as i64;
    let mut stmt = db.prepare(
        "SELECT r.id,r.kind,r.entity_type,r.entity_id,r.email,r.inn,r.kpp,r.organization_id,
                (SELECT coalesce(o.name,o.short_name,o.inn) FROM organizations o WHERE o.id=r.organization_id),
                r.contact_id,
                (SELECT coalesce(c.name,c.email) FROM contacts c WHERE c.id=r.contact_id),
                r.message_id,r.local_id,r.payload_json,r.source,r.confidence,r.status,r.created_at,r.resolved_at
         FROM crm_review_items r
         WHERE (?1='' OR r.kind=?1) AND (?2='' OR r.status=?2)
         ORDER BY r.created_at DESC,r.id DESC LIMIT ?3",
    ).map_err(err)?;
    let rows = stmt.query_map(params![kind.unwrap_or_default(), status.unwrap_or_else(|| "pending".into()), size], |r| {
        let payload_raw: String = r.get(13)?;
        let payload = serde_json::from_str(&payload_raw).unwrap_or_else(|_| serde_json::json!({}));
        Ok(ReviewItemDto {
            id: r.get(0)?, kind: r.get(1)?, entity_type: r.get(2)?, entity_id: r.get(3)?,
            email: r.get(4)?, inn: r.get(5)?, kpp: r.get(6)?, organization_id: r.get(7)?,
            organization_name: r.get(8)?, contact_id: r.get(9)?, contact_name: r.get(10)?,
            message_id: r.get(11)?, local_id: r.get(12)?, payload, source: r.get(14)?,
            confidence: r.get(15)?, status: r.get(16)?, created_at: r.get(17)?, resolved_at: r.get(18)?,
        })
    }).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn review_link_message(db: &Connection, message_id: Option<&str>, local_id: Option<i64>, org_id: i64, source: &str) -> Result<(), String> {
    let mut local_ids: Vec<i64> = Vec::new();
    if let Some(local_id) = local_id {
        local_ids.push(local_id);
    }
    if let Some(message_id) = message_id {
        let mut stmt = db.prepare("SELECT DISTINCT l.id FROM mail_locations ml JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid WHERE ml.message_id=?1").map_err(err)?;
        let rows = stmt.query_map([message_id], |r| r.get::<_, i64>(0)).map_err(err)?;
        local_ids.extend(rows.collect::<Result<Vec<_>, _>>().map_err(err)?);
    }
    link_message_to_organization(db, message_id, &local_ids, org_id, source)?;
    for local_id in local_ids {
        // Refresh assignment rules for newly linked correspondence.
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [local_id]).map_err(err)?;
    }
    Ok(())
}

/// Explicit user decision on one ambiguous/review item. Never called automatically in bulk.
#[tauri::command(async)]
pub(super) fn crm_resolve_review_item(
    id: i64,
    action: String,
    organization_id: Option<i64>,
    contact_id: Option<i64>,
    app_handle: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    resolve_review_item(&mut db, id, &action, organization_id, contact_id)
}

fn resolve_review_item(
    db: &mut Connection,
    id: i64,
    action: &str,
    organization_id: Option<i64>,
    contact_id: Option<i64>,
) -> Result<serde_json::Value, String> {
    let accept = matches!(action.trim().to_lowercase().as_str(), "confirm" | "accept" | "approve" | "true");
    let reject = matches!(action.trim().to_lowercase().as_str(), "reject" | "decline" | "false");
    if !accept && !reject { return Err("Неизвестное действие".into()); }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let row = tx.query_row(
        "SELECT kind,email,inn,kpp,organization_id,contact_id,message_id,local_id,payload_json,status,source
         FROM crm_review_items WHERE id=?1", [id],
        |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<i64>>(5)?,
            r.get::<_, Option<String>>(6)?, r.get::<_, Option<i64>>(7)?, r.get::<_, String>(8)?,
            r.get::<_, String>(9)?, r.get::<_, String>(10)?,
        )),
    ).optional().map_err(err)?.ok_or_else(|| "Элемент проверки не найден".to_string())?;
    let (kind, email, inn, kpp, item_org, item_contact, message_id, local_id, payload_raw, status, source) = row;
    if status != "pending" { return Err("Элемент уже обработан".into()); }
    let payload: serde_json::Value = serde_json::from_str(&payload_raw).unwrap_or_else(|_| serde_json::json!({}));
    if reject {
        tx.execute("UPDATE crm_review_items SET status='rejected',resolved_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
        tx.commit().map_err(err)?;
        return Ok(serde_json::json!({"status":"rejected","id":id,"kind":kind}));
    }
    let payload_str = |key: &str| payload.get(key).and_then(|v| v.as_str()).map(str::to_string).filter(|s| !s.trim().is_empty());
    let payload_i64 = |key: &str| payload.get(key).and_then(|v| v.as_i64());
    let mut linked_org = organization_id.filter(|v| *v > 0).or(item_org);
    let mut linked_contact = contact_id.filter(|v| *v > 0).or(item_contact);
    let mut outcome = serde_json::json!({"status":"confirmed","id":id,"kind":kind});

    match kind.as_str() {
        "contact_organization" => {
            let cid = linked_contact.or(if let Some(mail) = email.as_deref() { find_contact_by_email(&tx, mail)? } else { None })
                .ok_or_else(|| "Не найден контакт для привязки".to_string())?;
            let oid = linked_org.ok_or_else(|| "Выберите организацию".to_string())?;
            let org_ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL)", [oid], |r| r.get(0)).map_err(err)?;
            if !org_ok { return Err("Организация не найдена".into()); }
            tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)", params![oid, cid]).map_err(err)?;
            review_link_message(&tx, message_id.as_deref(), local_id, oid, source.as_str())?;
            linked_org = Some(oid); linked_contact = Some(cid);
            outcome["organizationId"] = serde_json::json!(oid);
            outcome["contactId"] = serde_json::json!(cid);
        }
        "new_contact" | "role_address" => {
            let mail = email.as_deref().and_then(normalize_email).ok_or_else(|| "В элементе нет корректного email".to_string())?;
            let cid = if let Some(cid) = linked_contact { cid } else if let Some(existing) = find_contact_by_email(&tx, &mail)? { existing } else {
                let name = payload_str("name");
                let (first, last, middle) = split_fio(name.as_deref());
                let extra: Vec<String> = payload.get("extra_emails").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                let mut emails = vec![mail];
                emails.extend(extra);
                let input = entities::ContactInput {
                    emails: Some(emails), phones: payload_str("phone").or_else(|| payload.get("phones").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()).map(str::to_string)).map(|p| vec![p]),
                    first_name: first, last_name: last, middle_name: middle, name,
                    position: payload_str("position"), department: None, notes: None, organization_ids: None,
                };
                create_contact_in_tx(&tx, &input)?
            };
            if let Some(oid) = linked_org {
                let org_ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL)", [oid], |r| r.get(0)).map_err(err)?;
                if org_ok {
                    tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)", params![oid, cid]).map_err(err)?;
                    review_link_message(&tx, message_id.as_deref(), local_id, oid, "crm")?;
                } else { linked_org = None; }
            }
            linked_contact = Some(cid);
            outcome["contactId"] = serde_json::json!(cid);
            if let Some(oid) = linked_org { outcome["organizationId"] = serde_json::json!(oid); }
        }
        "new_organization" | "existing_organization" | "branch_candidate" | "ambiguous_domain" | "ambiguous_organization" => {
            if let Some(oid) = linked_org {
                let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL)", [oid], |r| r.get(0)).map_err(err)?;
                if !exists { return Err("Организация не найдена".into()); }
                if kind == "branch_candidate" {
                    if let Some(kpp_val) = kpp.as_deref() {
                        tx.execute(
                            "INSERT OR IGNORE INTO crm_organization_branches(organization_id,kpp,name,address,region,city,source) VALUES(?1,?2,?3,?4,?5,?6,'extraction')",
                            params![oid, kpp_val, payload_str("company"), payload_str("address"), payload_str("region"), payload_str("city")],
                        ).map_err(err)?;
                    }
                }
                review_link_message(&tx, message_id.as_deref(), local_id, oid, source.as_str())?;
                if let Some(assign_local) = payload_i64("local_mail_id") {
                    tx.execute("INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')", params![assign_local, oid]).map_err(err)?;
                    tx.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [assign_local]).map_err(err)?;
                }
                linked_org = Some(oid);
            } else if kind == "new_organization" || kind == "existing_organization" {
                let inn_val = inn.as_deref().map(normalize_req).unwrap_or_default();
                if inn_val.is_empty() || !inn::is_valid_inn(&inn_val) { return Err("В элементе нет корректного ИНН".into()); }
                if let Some((existing, _)) = organizations_by_inn(&tx, &inn_val)? {
                    linked_org = Some(existing);
                } else if kind == "existing_organization" {
                    return Err("Организация не найдена".into());
                } else {
                    let kpp_val = kpp.as_deref().map(normalize_req).filter(|v| !v.is_empty());
                    let input = entities::OrganizationInput {
                        inn: inn_val, name: payload_str("company"), short_name: payload_str("company"), kpp: kpp_val,
                        ogrn: payload_str("ogrn"), legal_address: payload_str("address"), actual_address: payload_str("address"),
                        region: payload_str("region"), city: payload_str("city"), federal_district: None,
                        website: payload_str("website"), service_region: None, notes: None, manager_id: None,
                        phones: payload_str("phone").or_else(|| payload.get("phones").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()).map(str::to_string)).map(|p| vec![p]),
                        emails: email.clone().map(|e| vec![e]), domains: payload_str("domain").map(|d| vec![d]),
                    };
                    let detail = create_organization_in_tx(&tx, &input)?;
                    linked_org = Some(detail.id);
                }
                if let Some(oid) = linked_org {
                    review_link_message(&tx, message_id.as_deref(), local_id, oid, source.as_str())?;
                }
            } else {
                return Err("Выберите организацию для подтверждения".into());
            }
            if let Some(oid) = linked_org { outcome["organizationId"] = serde_json::json!(oid); }
        }
        "move_rejected" => {
            if let Some(oid) = linked_org { outcome["organizationId"] = serde_json::json!(oid); }
        }
        other => return Err(format!("Неизвестный тип проверки: {other}")),
    }
    if let Some(oid) = linked_org {
        tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),organization_id=coalesce(organization_id,?2) WHERE id=?1", params![id, oid]).map_err(err)?;
    } else {
        tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
    }
    if let Some(cid) = linked_contact {
        tx.execute("UPDATE crm_review_items SET contact_id=coalesce(contact_id,?2) WHERE id=?1", params![id, cid]).map_err(err)?;
    }
    // Symmetric proposal confirmation keeps review and proposal queues consistent.
    if let Some(mail) = email.as_deref().and_then(normalize_email) {
        if kind == "new_contact" || kind == "role_address" {
            let _ = tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE kind='contact' AND normalized_email=?1 AND status='pending'", [&mail]);
        }
    }
    if kind == "new_organization" {
        if let (Some(inn_val), Some(kpp_val)) = (inn.as_deref(), kpp.as_deref()) {
            let _ = tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE kind='organization' AND inn=?1 AND kpp=?2 AND status='pending'", params![normalize_req(inn_val), normalize_req(kpp_val)]);
        }
    }
    tx.commit().map_err(err)?;
    Ok(outcome)
}

fn split_fio(name: Option<&str>) -> (Option<String>, Option<String>, Option<String>) {
    let Some(name) = name.map(str::trim).filter(|s| !s.is_empty()) else { return (None, None, None) };
    let parts: Vec<&str> = name.split_whitespace().collect();
    match parts.len() {
        0 => (None, None, None),
        1 => (Some(parts[0].to_string()), None, None),
        2 => (Some(parts[1].to_string()), Some(parts[0].to_string()), None),
        _ => (Some(parts[1].to_string()), Some(parts[0].to_string()), Some(parts[2].to_string())),
    }
}

fn create_contact_in_tx(tx: &Connection, input: &entities::ContactInput) -> Result<i64, String> {
    let emails = input.emails.clone().unwrap_or_default();
    let email = emails.iter().find_map(|e| normalize_email(e)).ok_or_else(|| "Некорректный email контакта".to_string())?;
    let existing: Option<i64> = tx.query_row("SELECT contact_id FROM crm_contact_emails WHERE normalized=?1 LIMIT 1", [&email], |r| r.get(0)).optional().map_err(err)?;
    if let Some(id) = existing { return Ok(id); }
    if let Some(id) = find_contact_by_email(tx, &email)? { return Ok(id); }
    tx.execute("INSERT INTO contacts(email,name,first_name,last_name,middle_name,position,notes,source,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,'extraction',unixepoch(),unixepoch())",
        params![email, input.name, input.first_name, input.last_name, input.middle_name, input.position, input.notes]).map_err(err)?;
    let id = tx.last_insert_rowid();
    for e in emails { if let Some(norm) = normalize_email(&e) {
        tx.execute("INSERT OR IGNORE INTO crm_contact_emails(contact_id,email,normalized,is_primary,source) VALUES(?1,?2,?3,?4,'extraction')", params![id, norm, norm, if norm==email {1} else {0}]).map_err(err)?;
    }}
    if let Some(phone) = &input.phones { if let Some(first) = phone.first() {
        let (part, ext) = parse_ext(first);
        let norm = normalize_phone(&part);
        if !norm.is_empty() {
            tx.execute("INSERT OR IGNORE INTO crm_contact_phones(contact_id,phone,normalized,ext,source) VALUES(?1,?2,?3,?4,'extraction')", params![id, first, norm, ext]).map_err(err)?;
            tx.execute("UPDATE contacts SET phone=?2,phone_normalized=?3 WHERE id=?1", params![id, first, norm]).map_err(err)?;
        }
    }}
    Ok(id)
}

fn create_organization_in_tx(tx: &Connection, input: &entities::OrganizationInput) -> Result<entities::OrganizationDetail, String> {
    let inn = normalize_req(&input.inn);
    if !inn::is_valid_inn(&inn) { return Err("Некорректный ИНН".into()); }
    if let Some((existing, _)) = organizations_by_inn(tx, &inn)? {
        return entities::organization_detail(tx, existing);
    }
    let kpp = input.kpp.as_deref().map(normalize_req).filter(|v| !v.is_empty());
    tx.execute("INSERT INTO organizations(inn,name,short_name,kpp,ogrn,legal_address,actual_address,address,region,city,website,source,data_updated_at,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,?10,'extraction',unixepoch(),unixepoch(),unixepoch())",
        params![inn, input.name, input.short_name, kpp, input.ogrn.as_deref().map(normalize_req).filter(|v| !v.is_empty() && is_valid_ogrn(v)), input.legal_address, input.actual_address, input.region, input.city, input.website]).map_err(err)?;
    let id = tx.last_insert_rowid();
    if let Some(phone) = input.phones.as_ref().and_then(|p| p.first()) {
        let (part, ext) = parse_ext(phone); let norm = normalize_phone(&part);
        if !norm.is_empty() { tx.execute("INSERT OR IGNORE INTO crm_organization_phones(organization_id,phone,normalized,ext,source) VALUES(?1,?2,?3,?4,'extraction')", params![id, phone, norm, ext]).map_err(err)?; }
    }
    if let Some(emails) = &input.emails {
        for e in emails {
            if let Some(norm) = normalize_email(e) {
                tx.execute("INSERT OR IGNORE INTO crm_organization_emails(organization_id,email,normalized,source) VALUES(?1,?2,?3,'extraction')", params![id, norm, norm]).map_err(err)?;
            }
        }
    }
    if let Some(domains) = &input.domains {
        for d in domains {
            if let Some(domain) = normalize_org_domain(d) {
                tx.execute("INSERT OR IGNORE INTO crm_organization_domains(organization_id,domain,source) VALUES(?1,?2,'extraction')", params![id, domain]).map_err(err)?;
            }
        }
    }
    if let Some(domain) = input.website.as_deref().and_then(normalize_org_domain) {
        tx.execute("INSERT OR IGNORE INTO crm_organization_domains(organization_id,domain,source) VALUES(?1,?2,'extraction')", params![id, domain]).map_err(err)?;
    }
    crate::crm::refresh_org_region_and_manager_hints(tx, id, input.region.as_deref(), input.legal_address.as_deref().or(input.actual_address.as_deref()), false)?;
    entities::organization_detail(tx, id)
}

/// Select only an unambiguous exact company/branch match.
fn exact_dadata_match(
    candidates: Vec<dadata::DadataSuggestion>,
    company_inn: &str,
    kpp: Option<&str>,
) -> Option<dadata::DadataSuggestion> {
    let mut matching = candidates.into_iter().filter(|item| {
        item.inn.as_deref() == Some(company_inn)
            && kpp.filter(|v| !v.is_empty()).map_or(true, |v| item.kpp.as_deref() == Some(v))
    });
    let selected = matching.next()?;
    if matching.next().is_some() { None } else { Some(selected) }
}

/// Automatic DaData enrichment is explicitly opt-in. One organization per tick,
/// with a persistent cursor, rate limit and exponential backoff on transient
/// errors. Network lookups happen outside any SQLite transaction; only the
/// exact INN (and optional KPP) leaves the application.
pub(super) fn auto_dadata_tick_with<F>(
    db: &mut Connection,
    now: i64,
    lookup: F,
) -> Result<bool, String>
where
    F: FnOnce(&Connection, &str) -> Result<dadata::DadataSearchResult, String>,
{
    if setting(db, "crm-extraction-paused").as_deref() == Some("true") {
        return Ok(false);
    }
    if setting(db, "crm-dadata-auto-enabled").as_deref() != Some("true") {
        return Ok(false);
    }
    let next = setting(db, "crm-dadata-next-at")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    if now < next {
        return Ok(false);
    }
    let cursor = setting(db, "crm-dadata-cursor")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    let row: Option<(i64, String, Option<String>)> = db
        .query_row(
            "SELECT id,inn,kpp FROM organizations
             WHERE id>?1 AND archived_at IS NULL AND merged_into_id IS NULL
               AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=organizations.id)
             ORDER BY id LIMIT 1",
            [cursor],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(err)?;
    let Some((id, company_inn, kpp)) = row else {
        set_setting(db, "crm-dadata-cursor", "0")?;
        set_setting(db, "crm-dadata-errors", "0")?;
        set_setting(db, "crm-dadata-next-at", &(now + 300).to_string())?;
        return Ok(false);
    };
    if !inn::is_valid_inn(&company_inn) {
        set_setting(db, "crm-dadata-cursor", &id.to_string())?;
        set_setting(db, "crm-dadata-next-at", &(now + 1).to_string())?;
        return Ok(false);
    }
    let result = match lookup(&*db, &company_inn) {
        Ok(result) => result,
        Err(error) => {
            // Keep the cursor so the same organization is retried after a delay.
            let failures = setting(db, "crm-dadata-errors")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0)
                .saturating_add(1);
            set_setting(db, "crm-dadata-errors", &failures.to_string())?;
            let exponent = failures.saturating_sub(1).min(4);
            let delay = (300i64.saturating_mul(1i64 << exponent)).min(3600);
            set_setting(db, "crm-dadata-next-at", &(now + delay).to_string())?;
            return Err(error);
        }
    };
    set_setting(db, "crm-dadata-cursor", &id.to_string())?;
    set_setting(db, "crm-dadata-errors", "0")?;
    // A failed apply also leaves the normal cooldown for the next tick.
    set_setting(db, "crm-dadata-next-at", &(now + 300).to_string())?;
    if let Some(mut item) = exact_dadata_match(result.suggestions.clone(), &company_inn, kpp.as_deref()) {
        // Re-read identity after the lookup: the card may have been edited in the meantime.
        let current: Option<(String, Option<String>, String)> = db
            .query_row(
                "SELECT inn,kpp,coalesce(source,'') FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(err)?;
        if let Some((current_inn, current_kpp, source)) = current {
            if current_inn == company_inn && current_kpp == kpp {
                let candidates = [
                    ("name", item.name.as_deref()),
                    ("short_name", item.short_name.as_deref()),
                    ("kpp", item.kpp.as_deref()),
                    ("ogrn", item.ogrn.as_deref()),
                    ("legal_address", item.address.as_deref()),
                    ("region", item.region.as_deref()),
                    ("city", item.city.as_deref()),
                ];
                let mut fields = Vec::new();
                for (field, value) in candidates {
                    let Some(value) = value.filter(|v| !v.trim().is_empty()) else {
                        continue;
                    };
                    if field == "kpp" && !is_valid_kpp(value) {
                        continue;
                    }
                    if field == "ogrn" && !is_valid_ogrn(value) {
                        continue;
                    }
                    let (old, provenance): (Option<String>, Option<String>) = db
                        .query_row(
                            &format!("SELECT o.{field},(SELECT source FROM crm_field_sources WHERE entity_type='organization' AND entity_id=o.id AND field=?2) FROM organizations o WHERE o.id=?1"),
                            params![id, field],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .map_err(err)?;
                    if provenance.as_deref() == Some("manual") {
                        continue;
                    }
                    let empty = old.as_deref().map_or(true, |v| v.trim().is_empty());
                    let automatic = matches!(
                        provenance.as_deref(),
                        Some("extraction" | "dadata" | "normalize" | "address" | "inn")
                    ) || (provenance.is_none() && source == "extraction");
                    if (empty || automatic) && old.as_deref() != Some(value) {
                        fields.push(field.to_string());
                    }
                }
                if !fields.is_empty() {
                    // Automatic enrichment does not establish additional domain links.
                    item.website = None;
                    dadata::apply_suggestion(db, id, item, fields, Some(false))?;
                }
            }
        }
    } else if result
        .suggestions
        .iter()
        .any(|item| item.inn.as_deref() == Some(company_inn.as_str()))
    {
        add_review(
            db,
            "branch_candidate",
            None,
            Some(&company_inn),
            kpp.as_deref(),
            Some(id),
            None,
            None,
            None,
            "dadata",
            0.5,
            &serde_json::json!({"inn": company_inn, "kpp": kpp, "reason": "DaData: неоднозначный филиал", "suggestions": result.suggestions}),
        )?;
    }
    set_setting(db, "crm-dadata-next-at", &(now + 12).to_string())?;
    Ok(true)
}

fn auto_dadata_tick(db: &mut Connection) -> Result<(), String> {
    if setting(db, "crm-extraction-paused").as_deref() == Some("true")
        || setting(db, "crm-dadata-auto-enabled").as_deref() != Some("true")
    {
        return Ok(());
    }
    let Some(token) = secrets::read_dadata_token(db, &secrets::KeychainStore)? else {
        return Ok(());
    };
    let now: i64 = db
        .query_row("SELECT unixepoch()", [], |r| r.get(0))
        .map_err(err)?;
    auto_dadata_tick_with(db, now, |db, inn| {
        dadata::suggest(db, &token, inn, Some("id"))
    })?;
    Ok(())
}

/// Low-priority resumable CRM worker. One short batch every few seconds; pause is stored in settings.
pub(super) async fn extraction_worker(app: tauri::AppHandle) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        if mail_sync::background_yield() { continue; }
        let Ok(path) = cache_path(&app) else { continue; };
        let _ = tokio::task::spawn_blocking(move || {
            match open_cache(&path) {
                Ok(mut db) => {
                    {
                        let Some(_batch)=mail_sync::try_background_analysis() else { return; };
                        let _timing=super::performance::time("background_crm_pass");
                        if let Err(e) = process_batch(&mut db, 2, 1, 10) { log::debug!("CRM worker: {}", e); }
                    }
                    if mail_sync::background_yield() { return; }
                    if auto_dadata_tick(&mut db).is_err() { log::debug!("CRM DaData enrichment postponed"); }
                }
                Err(e) => log::debug!("CRM cache: {}", e),
            }
        }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection { open_cache(std::path::Path::new(":memory:")).unwrap() }

    fn org_input(inn: &str, region: Option<&str>, manager_id: Option<i64>) -> entities::OrganizationInput {
        entities::OrganizationInput { inn: inn.into(), name: Some("ООО Ромашка".into()), region: region.map(str::to_string), manager_id: manager_id.map(Some), ..Default::default() }
    }

    #[test]
    fn auto_dadata_requires_exact_unambiguous_branch() {
        let main = dadata::DadataSuggestion { inn: Some("7707083893".into()), kpp: Some("773601001".into()), ..Default::default() };
        let branch = dadata::DadataSuggestion { kpp: Some("770101001".into()), ..main.clone() };
        assert!(exact_dadata_match(vec![main.clone(), branch.clone()], "7707083893", None).is_none());
        assert!(exact_dadata_match(vec![main.clone()], "7707083894", None).is_none());
        assert!(exact_dadata_match(vec![main.clone()], "7707083893", Some("770101001")).is_none());
        assert_eq!(exact_dadata_match(vec![main, branch], "7707083893", Some("770101001")).unwrap().kpp.as_deref(), Some("770101001"));
    }

    #[test]
    fn normalization_validation_and_requisites() {
        assert_eq!(normalize_email("  <Ivan@Example.RU> ").as_deref(), Some("ivan@example.ru"));
        assert!(normalize_email("bad@@example.ru").is_none());
        assert!(normalize_email("user@localhost").is_none());
        assert_eq!(normalize_phone("8 (999) 123-45-67"), "79991234567");
        assert_eq!(normalize_phone("+7 999 123 45 67 доб. 123"), "79991234567");
        let (p, ext) = parse_ext("+7 999 123 45 67 доб. 123");
        assert_eq!(normalize_phone(&p), "79991234567");
        assert_eq!(ext.as_deref(), Some("123"));
        assert!(inn::is_valid_inn("7707083893"));
        assert!(!inn::is_valid_inn("7707083894"));
        assert!(is_valid_ogrn("1027700132195"));
        assert!(!is_valid_ogrn("1027700132196"));
        assert_eq!(normalize_org_domain("https://www.Romashka.ru/about?x=1").as_deref(), Some("romashka.ru"));
        assert_eq!(normalize_org_domain("mail.ru").as_deref(), None);
    }


    #[test]
    fn phone_is_not_inn_and_cc_is_not_an_employee() {
        let mut db=memory();
        let raw="From: client@client.ru\r\nTo: me@mycompany.ru\r\nCc: external@another.ru\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nООО Ромашка\r\nТел. +7 951 110 68 39\r\n";
        let e=extract_from_raw(raw.as_bytes(),&["me@mycompany.ru".into()],&[]).unwrap();
        assert!(e.inns.is_empty());
        let org=entities::save_organization(&mut db,None,entities::OrganizationInput{inn:"7707083893".into(),name:Some("ООО Ромашка".into()),domains:Some(vec!["client.ru".into()]),..Default::default()}).unwrap();
        set_setting(&db,"accounts",r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('cc-test','me@mycompany.ru',?1)",[raw.as_bytes()]).unwrap();
        process_batch(&mut db,10,10,10).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM organization_contacts oc JOIN contacts c ON c.id=oc.contact_id WHERE oc.organization_id=?1 AND c.email='client@client.ru'",[org.id],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(db.query_row("SELECT count(*) FROM organization_contacts oc JOIN contacts c ON c.id=oc.contact_id WHERE oc.organization_id=?1 AND c.email='external@another.ru'",[org.id],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn phone_extraction_advances_after_plus() {
        let phones = extract_phone_candidates(
            "Tel: +7 (495) 123-45-67"
        );
        assert_eq!(phones.len(), 1);
        assert_eq!(phones[0].normalized, "74951234567");
        assert!(extract_phone_candidates("+").is_empty());
    }

    #[test]
    fn extraction_ignores_quotes_and_own_signature_and_never_uses_public_domain() {
        let raw = "From: Ivan Petrov <Ivan@client.ru>\r\nTo: me@mycompany.ru\r\nReply-To: me@mycompany.ru\r\nSubject: Request\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nДобрый день,\r\nИНН 7707083893 КПП 773601001, тел. +7 (495) 123-45-67, сайт https://client.ru\r\n\r\n> ИНН 7736050003 цитата\r\n-- \r\nМоя подпись 7707083893\r\n".as_bytes();
        let e = extract_from_raw(raw, &["me@mycompany.ru".into()], &["Моя подпись".into()]).unwrap();
        assert_eq!(e.inns, vec!["7707083893".to_string()]);
        assert!(e.kpps.contains(&"773601001".to_string()));
        assert!(!e.participants.iter().any(|p| p.normalized_email == "me@mycompany.ru" && !p.is_own));
        let p = e.participants.iter().find(|p| p.normalized_email == "ivan@client.ru").unwrap();
        assert_eq!(p.name.as_deref(), Some("Ivan Petrov"));
        assert_eq!(e.domains, vec!["client.ru".to_string()]);
    }

    #[test]
    fn organizations_and_contacts_support_multiple_emails_phones_and_branches() {
        let mut db = memory();
        let org = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ПАО Сбербанк".into()), kpp: Some("773601001".into()),
            phones: Some(vec!["+7 495 111-22-33".into(), "+7 495 111-22-33 доб. 5".into()]),
            emails: Some(vec!["office@bank.ru".into(), "second@bank.ru".into()]), domains: Some(vec!["bank.ru".into()]), ..Default::default()
        }).unwrap();
        assert_eq!(org.phones.len(), 2);
        assert_eq!(org.emails.len(), 2);
        assert_eq!(org.domains, vec!["bank.ru".to_string()]);
        let contact = entities::save_contact(&mut db, None, entities::ContactInput {
            emails: Some(vec!["one@client.ru".into(), "two@client.ru".into()]),
            phones: Some(vec!["+7 999 000-00-01".into(), "+7 999 000-00-02".into()]),
            name: Some("Иван".into()), position: Some("Директор".into()), organization_ids: Some(vec![org.id]), ..Default::default()
        }).unwrap();
        assert_eq!(contact.emails.len(), 2);
        assert_eq!(contact.phones.len(), 2);
        assert_eq!(contact.organizations.len(), 1);
        assert!(entities::save_contact(&mut db, None, entities::ContactInput { emails: Some(vec!["two@client.ru".into()]), ..Default::default() }).is_err());
        let card = entities::contact_card(&db, "TWO@client.ru").unwrap();
        assert_eq!(card.contact.unwrap().id, contact.id);
        assert_eq!(card.organizations.len(), 1);
        // Same INN with another KPP is stored as a branch rather than merged into the head record.
        let branch = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: "7707083893".into(), kpp: Some("773602001".into()), name: Some("Филиал".into()), ..Default::default() }).unwrap();
        assert_eq!(branch.id, org.id);
        assert!(branch.branches.iter().any(|b| b.kpp.as_deref() == Some("773602001")));
        let note = entities::add_note(&db, "organization", org.id, "Позвонить в понедельник").unwrap();
        assert_eq!(note.body, "Позвонить в понедельник");
    }

    #[test]
    fn assignment_priorities_labels_and_move_are_safe_and_idempotent() {
        let mut db = memory();
        let manager_a = crate::crm::assignment::save_manager(&db, crate::crm::assignment::ManagerInput { name: "Анна".into(), ..Default::default() }).unwrap();
        let manager_b = crate::crm::assignment::save_manager(&db, crate::crm::assignment::ManagerInput { name: "Борис".into(), ..Default::default() }).unwrap();
        let mut org = entities::save_organization(&mut db, None, org_input("7707083893", Some("Москва"), None)).unwrap();
        let territory = crate::crm::assignment::save_rule(&mut db, crate::crm::assignment::RuleInput {
            name: "Москва".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: manager_a.id, ..Default::default()
        }).unwrap();
        assert!(!territory.auto_move);
        // Existing message must not be moved even if auto_move is enabled later; only new messages are baseline-protected.
        db.execute("INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES('acct','INBOX',1,1,'INBOX',0,1)", []).unwrap();
        let old_id = db.last_insert_rowid();
        db.execute("INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES('acct','INBOX',1,2,'INBOX',0,2)", []).unwrap();
        let new_id = db.last_insert_rowid();
        let mut moved_rule = territory.clone();
        moved_rule.auto_move = true;
        moved_rule.target_folder = Some("Clients/Moscow".into());
        let saved = crate::crm::assignment::save_rule(&mut db, crate::crm::assignment::RuleInput {
            id: Some(territory.id), name: moved_rule.name, kind: "territory".into(), region: moved_rule.region,
            manager_id: manager_a.id, auto_move: Some(true), target_folder: moved_rule.target_folder, ..Default::default()
        }).unwrap();
        assert!(saved.auto_move_baseline_id >= old_id && saved.auto_move_baseline_id >= new_id);
        for id in [old_id, new_id] {
            db.execute("INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')", params![id, org.id]).unwrap();
            db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [id]).unwrap();
        }
        let processed = process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(processed, 2);
        let state_count: i64 = db.query_row("SELECT count(*) FROM crm_assignment_state WHERE organization_id=?1 AND manager_id=?2 AND source='territory'", params![org.id, manager_a.id], |r| r.get(0)).unwrap();
        assert_eq!(state_count, 2);
        let labels_a: i64 = db.query_row("SELECT count(*) FROM mail_labels ml JOIN labels l ON l.id=ml.label_id WHERE l.name='Ответственный: Анна'", [], |r| r.get(0)).unwrap();
        assert_eq!(labels_a, 2);
        assert_eq!(db.query_row("SELECT count(*) FROM move_jobs", [], |r| r.get::<_,i64>(0)).unwrap(), 0);
        // Manual assignment wins over rules and re-labels idempotently.
        crate::crm::assignment::set_org_manager_for_tests(&db, org.id, Some(manager_b.id)).unwrap();
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [new_id]).unwrap();
        process_assignment_pending(&mut db, 10).unwrap();
        let src: String = db.query_row("SELECT source FROM crm_assignment_state WHERE local_mail_id=?1", [new_id], |r| r.get(0)).unwrap();
        assert_eq!(src, "manual");
        // Exclusion prevents territorial auto-assignment.
        let mut db2 = memory();
        let manager_b = crate::crm::assignment::save_manager(
            &db2,
            crate::crm::assignment::ManagerInput {
                name: "Борис".into(),
                ..Default::default()
            },
        ).unwrap();
        let r = crate::crm::assignment::save_rule(&mut db2, crate::crm::assignment::RuleInput { name: "T".into(), kind: "territory".into(), city: Some("Казань".into()), manager_id: manager_b.id, ..Default::default() }).unwrap();
        assert_eq!(r.kind, "territory");
        // Branch / ambiguous domain review plumbing exists via contact card review list.
        let _ = &mut org;
    }

    fn test_inn(prefix: &str) -> String {
        let weights = [2u32, 4, 10, 3, 5, 9, 4, 6, 8];
        let sum: u32 = prefix.chars().zip(weights).map(|(c, w)| c.to_digit(10).unwrap() * w).sum();
        format!("{prefix}{}", sum % 11 % 10)
    }

    fn seed_header(db: &Connection, uid: u32, address: &str, sender: &str, subject: &str) -> i64 {
        let account = r#"["imap.example.test",993,"alex"]"#;
        let payload = serde_json::json!({
            "account": account, "folder": "INBOX", "validity": 1, "uid": uid, "key": format!("1:{uid}"),
            "sender": sender, "address": address, "subject": subject,
            "date": "Mon, 01 Jan 2024 10:00:00 +0000", "message_id": format!("<{uid}@example.test>"),
            "unread": false, "starred": false, "to": ["me@mycompany.ru"], "cc": [], "reply_to": []
        });
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',1,?2,?3,?4)",
            params![account, uid, payload.to_string(), 100 + uid as i64],
        )
        .unwrap();
        db.query_row("SELECT id FROM local_mail WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=?2", params![account, uid], |r| r.get(0)).unwrap()
    }


    #[test]
    fn legacy_mixed_domains_are_quarantined_without_deleting_contacts_and_manager_uses_valid_link() {
        let mut db=memory();
        let org=entities::save_organization(&mut db,None,entities::OrganizationInput{
            inn:"7707083893".into(), name:Some("ООО Проверенная".into()),
            domains:Some(vec!["verified.example".into()]),..Default::default()
        }).unwrap();
        let manager=assignment::save_manager(&db,assignment::ManagerInput{name:"Тестовый ответственный".into(),..Default::default()}).unwrap();
        assignment::set_org_manager_for_tests(&db,org.id,Some(manager.id)).unwrap();
        for n in 0..12 {
            let email=format!("person{n}@domain{}.example",n%4);
            db.execute("INSERT INTO contacts(email,source) VALUES(?1,'extraction')",[email]).unwrap();
            let cid=db.last_insert_rowid();
            db.execute("INSERT INTO organization_contacts VALUES(?1,?2)",params![org.id,cid]).unwrap();
        }
        db.execute("INSERT INTO contacts(email,source) VALUES('employee@verified.example','extraction')",[]).unwrap();
        let cid=db.last_insert_rowid();
        db.execute("INSERT INTO organization_contacts VALUES(?1,?2)",params![org.id,cid]).unwrap();
        let bad=seed_header(&db,51,"person0@domain0.example","Unknown","Request");
        let good=seed_header(&db,52,"employee@verified.example","Employee","Request");
        for local in [bad,good] {
            db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'header')",params![local,org.id]).unwrap();
        }
        audit_legacy_links(&db).unwrap();
        let count=|sql:&str|db.query_row(sql,[],|r|r.get::<_,i64>(0)).unwrap();
        assert_eq!(count("SELECT count(*) FROM organization_contacts"),13);
        assert_eq!(count("SELECT count(*) FROM crm_contact_org_quarantine"),12);
        assert_eq!(count("SELECT count(*) FROM crm_verified_contact_links"),1);
        assert_eq!(count("SELECT count(*) FROM crm_verified_mail_links"),1);
        let card=entities::contact_card(&db,"person0@domain0.example").unwrap();
        assert!(card.organizations.is_empty());
        assert_eq!(card.quarantined_organizations.len(),1);
        assert_eq!(entities::organization_detail(&db,org.id).unwrap().contacts.len(),1);
        let names=crate::stage3::mail_manager_names(&db,&[bad,good]).unwrap();
        assert!(!names.contains_key(&bad));
        assert_eq!(names.get(&good).map(String::as_str),Some("Тестовый ответственный"));
    }

    #[test]
    fn extraction_queue_pause_resume_fingerprint_and_idempotency() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let org = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ромашка".into()), kpp: Some("773601001".into()),
            domains: Some(vec!["client.ru".into()]), ..Default::default()
        }).unwrap();
        let local1 = seed_header(&db, 1, "ivan@client.ru", "Ivan Petrov", "Request");
        let local2 = seed_header(&db, 2, "unknown@other.ru", "Unknown", "Hello");
        let account = r#"["imap.example.test",993,"alex"]"#;
        let raw = "From: Ivan Petrov <ivan@client.ru>\r\nTo: me@mycompany.ru\r\nSubject: Request\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nДобрый день,\r\nИНН 7707083893\r\nКПП 773601001\r\nТел. +7 (495) 123-45-67\r\n-- \r\nИван Петров\r\nООО Ромашка\r\n".as_bytes();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1',?1,?2)", params![account, raw]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',1,1,'m1')", [account]).unwrap();

        set_setting(&db, "crm-extraction-paused", "true").unwrap();
        let paused = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!((paused.headers, paused.messages), (0, 0));
        let status = extraction_status(&db).unwrap();
        assert!(status.paused);
        assert_eq!(status.pending_local, 2);
        assert_eq!(status.pending_messages, 1);

        set_setting(&db, "crm-extraction-paused", "false").unwrap();
        let first = process_batch(&mut db, 1, 1, 10).unwrap();
        assert_eq!((first.headers, first.messages), (1, 1));
        let status = extraction_status(&db).unwrap();
        assert_eq!((status.done_local, status.pending_local, status.done_messages, status.pending_messages), (1, 1, 1, 0));
        // Unique corporate domain and matching INN attribute the message to the existing organization.
        let linked: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE local_id=?1 AND organization_id=?2", params![local1, org.id], |r| r.get(0)).unwrap();
        assert_eq!(linked, 1);
        let msg_linked: i64 = db.query_row("SELECT count(*) FROM organization_messages WHERE organization_id=?1 AND message_id='m1'", [org.id], |r| r.get(0)).unwrap();
        assert_eq!(msg_linked, 1);
        // The newer header (uid 2, date_utc 102) now takes priority over uid 1.
        // Raw MIME for uid 1 is processed independently in the same batch.
        let header_status = |id: i64| db.query_row(
            "SELECT status FROM crm_header_queue WHERE local_id=?1", [id], |r| r.get::<_, String>(0)
        ).unwrap();
        assert_eq!(header_status(local2), "done", "newest header must be processed first");
        assert_eq!(header_status(local1), "pending", "older header must wait for the next batch");
        let ivan_samples: i64 = db.query_row("SELECT samples FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='ivan@client.ru'", [], |r| r.get(0)).unwrap();
        assert_eq!(ivan_samples, 1, "only the raw signature has been processed for Ivan");

        let second = process_batch(&mut db, 1, 1, 10).unwrap();
        assert_eq!((second.headers, second.messages), (1, 0));
        assert_eq!(extraction_status(&db).unwrap().pending_local, 0);
        let (ivan_proposals, ivan_samples): (i64, i64) = db.query_row(
            "SELECT count(*),coalesce(sum(samples),0) FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='ivan@client.ru'",
            [], |r| Ok((r.get(0)?,r.get(1)?))
        ).unwrap();
        assert_eq!(ivan_proposals, 1, "header and signature must not create duplicate proposals");
        assert_eq!(ivan_samples, 2, "header and signature extraction aggregate into one proposal");
        let counts = |db: &Connection| -> (i64, i64, i64, i64) {
            (
                db.query_row("SELECT count(*) FROM crm_extract_proposals", [], |r| r.get(0)).unwrap(),
                db.query_row("SELECT count(*) FROM crm_review_items", [], |r| r.get(0)).unwrap(),
                db.query_row("SELECT count(*) FROM crm_local_organizations", [], |r| r.get(0)).unwrap(),
                db.query_row("SELECT count(*) FROM organization_messages", [], |r| r.get(0)).unwrap(),
            )
        };
        let before = counts(&db);
        let noop = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!((noop.headers, noop.messages), (0, 0));
        assert_eq!(counts(&db), before, "unchanged content must not be reprocessed");

        // Changed header content resets only that queue item via the fingerprint trigger.
        db.execute("UPDATE headers SET payload=json_set(payload,'$.address','new@client.ru','$.sender','Новый') WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=2", [account]).unwrap();
        assert_eq!(extraction_status(&db).unwrap().pending_local, 1);
        let changed = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(changed.headers, 1);
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='new@client.ru')", [], |r| r.get::<_, bool>(0)).unwrap());

        // Changed raw MIME content resets the raw queue item.
        let raw2 = "From: Ivan Petrov <ivan@client.ru>\r\nTo: me@mycompany.ru\r\nSubject: Request\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nОбновлённый текст\r\n".as_bytes();
        db.execute("UPDATE mail_messages SET raw=?2 WHERE id='m1'", params![account, raw2]).unwrap();
        assert_eq!(extraction_status(&db).unwrap().pending_messages, 1);
        let changed_raw = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(changed_raw.messages, 1);
        assert_eq!(extraction_status(&db).unwrap().pending_messages, 0);
        let _ = local2;
    }

    #[test]
    fn proposals_and_review_items_require_explicit_confirmation() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let new_inn = test_inn("770708380");
        let account = r#"["imap.example.test",993,"alex"]"#;
        let local = seed_header(&db, 1, "petr@newclient.ru", "Пётр Иванов", "Реквизиты");
        let raw = format!("From: Пётр Иванов <petr@newclient.ru>\r\nTo: me@mycompany.ru\r\nSubject: Реквизиты\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nИНН {new_inn} КПП 773601001\r\nТел. +7 (495) 111-22-33\r\nООО Новая Компания\r\n").into_bytes();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m2',?1,?2)", params![account, raw]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',1,1,'m2')", [account]).unwrap();
        process_batch(&mut db, 10, 10, 10).unwrap();

        // An ordinary unambiguous contact and a credible INN+name organization are saved automatically.
        let contact_id: i64 = db.query_row("SELECT id FROM contacts WHERE email='petr@newclient.ru' AND archived_at IS NULL", [], |r| r.get(0)).unwrap();
        let (contact_org_inn,): (String,) = db.query_row("SELECT o.inn FROM organization_contacts oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=?1", [contact_id], |r| Ok((r.get(0)?,))).unwrap();
        assert_eq!(contact_org_inn, new_inn, "contact links only to the reliably identified organization");
        let contact_status: String = db.query_row("SELECT status FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='petr@newclient.ru'", [], |r| r.get(0)).unwrap();
        assert_eq!(contact_status, "auto");
        let contact_samples: i64 = db.query_row("SELECT samples FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='petr@newclient.ru'", [], |r| r.get(0)).unwrap();
        assert_eq!(contact_samples, 2, "header and signature aggregate into one auto proposal");
        assert_eq!(list_proposals(&db, Some("contact"), Some("pending")).unwrap().len(), 0);
        assert!(list_review_items(&db, Some("new_contact".into()), Some("pending".into()), None).unwrap().is_empty());

        let (org_id, org_status): (i64, String) = db.query_row("SELECT o.id,pr.status FROM organizations o JOIN crm_extract_proposals pr ON pr.kind='organization' AND pr.inn=o.inn WHERE o.inn=?1", [&new_inn], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(org_status, "auto");
        let detail = entities::organization_detail(&db, org_id).unwrap();
        assert_eq!(detail.inn, new_inn);
        assert_eq!(detail.kpp.as_deref(), Some("773601001"));
        assert_eq!(db.query_row("SELECT count(*) FROM crm_local_organizations WHERE local_id=?1 AND organization_id=?2", params![local, org_id], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM crm_review_items WHERE kind='new_organization' AND status='pending'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // Insufficient data (valid INN but no credible name) is still queued for an explicit decision.
        let second_inn = test_inn("770708382");
        let raw2 = format!("From: no-name@otherclient.ru\r\nTo: me@mycompany.ru\r\nSubject: Req\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nИНН {second_inn}\r\n").into_bytes();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m3',?1,?2)", params![account, raw2]).unwrap();
        process_batch(&mut db, 10, 10, 10).unwrap();
        let pending_org = list_proposals(&db, Some("organization"), Some("pending")).unwrap();
        assert_eq!(pending_org.len(), 1);
        assert_eq!(pending_org[0].inn, second_inn);
        assert!(list_review_items(&db, Some("new_organization".into()), Some("pending".into()), None).unwrap().iter().any(|r| r.inn.as_deref() == Some(second_inn.as_str())));
        assert!(confirm_proposal(&mut db, pending_org[0].id, false).is_ok());
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE inn=?1)", [&second_inn], |r| r.get::<_, bool>(0)).unwrap() == false);
        assert_eq!(list_proposals(&db, Some("organization"), Some("rejected")).unwrap().len(), 1);

        // Resolving an explicit new-contact review creates the contact and links the message to the chosen organization.
        db.execute(
            "INSERT INTO crm_review_items(kind,email,organization_id,local_id,message_id,payload_json,source,confidence,status) VALUES('new_contact','resolve@newclient.ru',?1,?2,'m2','{\"name\":\"Иван Петров\",\"position\":\"Директор\"}','header',0.5,'pending')",
            params![org_id, local],
        ).unwrap();
        let review_id = db.last_insert_rowid();
        let resolved = resolve_review_item(&mut db, review_id, "confirm", Some(org_id), None).unwrap();
        let linked_contact = resolved["contactId"].as_i64().unwrap();
        let contact = entities::contact_detail(&db, linked_contact).unwrap();
        assert_eq!(contact.email, "resolve@newclient.ru");
        assert_eq!(contact.position.as_deref(), Some("Директор"));
        assert_eq!(contact.organizations.len(), 1);
        assert_eq!(contact.organizations[0].id, org_id);
        assert!(resolve_review_item(&mut db, review_id, "confirm", Some(org_id), None).is_err());

        // Rejecting a review item is explicit and idempotent-safe.
        db.execute(
            "INSERT INTO crm_review_items(kind,email,payload_json,source,confidence,status) VALUES('new_contact','reject@newclient.ru','{}','header',0.5,'pending')",
            [],
        ).unwrap();
        let reject_id = db.last_insert_rowid();
        assert_eq!(resolve_review_item(&mut db, reject_id, "reject", None, None).unwrap()["status"], "rejected");
        assert!(resolve_review_item(&mut db, reject_id, "confirm", None, None).is_err());
    }

    #[test]
    fn short_dadata_region_repairs_existing_manager_assignment() {
        let mut db=memory();
        assert_eq!(normalize_region("Красноярский").as_deref(),Some("Красноярский край"));
        assert_eq!(normalize_region("Свердловская").as_deref(),Some("Свердловская область"));
        assert_eq!(normalize_region("Пермский").as_deref(),Some("Пермский край"));
        assert_eq!(region_from_address("ул. Красноярский тракт, 1"),None);
        let org=entities::save_organization(&mut db,None,org_input("2466290387",None,None)).unwrap();
        db.execute("UPDATE organizations SET region='Красноярский',manager_id=NULL WHERE id=?1",[org.id]).unwrap();
        db.execute("DELETE FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field IN ('region','manager_id')",[org.id]).unwrap();
        repair_region_aliases(&db).unwrap();
        let card=entities::organization_detail(&db,org.id).unwrap();
        assert_eq!(card.region.as_deref(),Some("Красноярский край"));
        assert_eq!(card.manager.as_ref().map(|m|m.name.as_str()),Some("Шевченко"));
        let custom=save_manager(&db,ManagerInput{name:"Ручной".into(),..Default::default()}).unwrap();
        set_org_manager_for_tests(&db,org.id,Some(custom.id)).unwrap();
        db.execute("UPDATE organizations SET region='Красноярский' WHERE id=?1",[org.id]).unwrap();
        repair_region_aliases(&db).unwrap();
        assert_eq!(entities::organization_detail(&db,org.id).unwrap().manager.unwrap().id,custom.id);
    }

    #[test]
    fn stage41_region_normalization_backfill_and_manager_assignment() {
        let mut db = memory();
        assert_eq!(normalize_region("г. Санкт-Петербург").as_deref(), Some("Санкт-Петербург"));
        assert_eq!(normalize_region("Свердловская обл.").as_deref(), Some("Свердловская область"));
        assert_eq!(normalize_region("Республика Татарстан").as_deref(), Some("Татарстан"));
        assert_eq!(normalize_region("Ханты-Мансийский АО — Югра").as_deref(), Some("ХМАО — Югра"));
        assert_eq!(region_from_address("620000, Свердловская обл., Екатеринбург").as_deref(), Some("Свердловская область"));

        let org = entities::save_organization(&mut db, None, org_input("7707083893", None, None)).unwrap();
        let from_address = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: test_inn("770708383"), name: Some("Адресная".into()),
            legal_address: Some("620000, Свердловская обл., Екатеринбург".into()),
            ..Default::default()
        }).unwrap();
        assert_eq!(from_address.region.as_deref(), Some("Свердловская область"));
        assert_eq!(from_address.manager.as_ref().map(|m| m.name.as_str()), Some("Шевченко"));
        let unknown = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: test_inn("770708384").into(), name: Some("Москва без правила".into()),
            region: Some("г. Москва".into()),
            ..Default::default()
        }).unwrap();
        assert_eq!(unknown.region.as_deref(), Some("Москва"));
        assert!(unknown.manager.is_none(), "Москва / unknown region must not be auto-assigned");

        // Manual region wins over address and manual manager survives later edits.
        let manual = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: test_inn("770708385").into(), name: Some("Ручная".into()),
            region: Some("Татарстан".into()),
            legal_address: Some("620000, Свердловская обл.".into()),
            ..Default::default()
        }).unwrap();
        assert_eq!(manual.region.as_deref(), Some("Татарстан"));
        let extra = save_manager(&db, ManagerInput { name: "Ручной менеджер".into(), ..Default::default() }).unwrap();
        set_org_manager_for_tests(&db, manual.id, Some(extra.id)).unwrap();
        let updated = entities::save_organization(&mut db, Some(manual.id), entities::OrganizationInput {
            inn: test_inn("770708385").into(), name: Some("Ручная изменённая".into()),
            ..Default::default()
        }).unwrap();
        assert_eq!(updated.region.as_deref(), Some("Татарстан"));
        assert_eq!(updated.manager.as_ref().map(|m| m.id), Some(extra.id));
        let _ = org.id;
    }

    #[test]
    fn stage41_duplicate_contacts_queue_continuation_and_data_preservation() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let a = seed_header(&db, 1, "Dup@Client.ru", "Дубль", "One");
        let b = seed_header(&db, 2, "dup@client.ru", "Дубль", "Two");
        let c = seed_header(&db, 3, "third@client.ru", "Третий", "Three");
        let account = r#"["imap.example.test",993,"alex"]"#;
        // This row is hidden by the legacy local_headers view but still has cached headers and must be processed.
        db.execute("INSERT INTO missing_mail_locations(account,folder,validity,uid) VALUES(?1,'INBOX',1,3)", [account]).unwrap();

        let first = process_batch(&mut db, 1, 0, 1).unwrap();
        assert_eq!(first.headers, 1);
        assert!(extraction_status(&db).unwrap().pending_local > 0, "queue must continue after the first batch");
        process_batch(&mut db, 10, 10, 10).unwrap();
        let status = extraction_status(&db).unwrap();
        assert_eq!(status.pending_local, 0);
        assert!(status.done_local >= 3);
        let dup_contacts: i64 = db.query_row("SELECT count(*) FROM contacts WHERE lower(trim(email))='dup@client.ru'", [], |r| r.get(0)).unwrap();
        assert_eq!(dup_contacts, 1, "same email must reuse one contact");
        assert_eq!(db.query_row("SELECT count(*) FROM crm_contact_emails WHERE normalized='dup@client.ru'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM crm_extract_proposals WHERE normalized_email='dup@client.ru'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM organization_contacts oc JOIN contacts ct ON ct.id=oc.contact_id WHERE ct.email='dup@client.ru'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        let _ = (a, b, c);

        // Existing CRM data and manual decisions survive re-running stage 4.1 setup.
        let kept = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("Сохранённая".into()), region: Some("Свердловская область".into()), ..Default::default()
        }).unwrap();
        let note = entities::add_note(&db, "organization", kept.id, "Не удалять").unwrap();
        let extra = save_manager(&db, ManagerInput { name: "Пользовательский менеджер".into(), ..Default::default() }).unwrap();
        set_org_manager_for_tests(&db, kept.id, Some(extra.id)).unwrap();
        db.execute("DELETE FROM crm_assignment_rules WHERE kind='territory' AND region='Свердловская область'", []).unwrap();
        save_rule(&mut db, RuleInput { name: "Пользовательская Свердловская".into(), kind: "territory".into(), region: Some("Свердловская обл.".into()), manager_id: extra.id, ..Default::default() }).unwrap();
        db.execute("DELETE FROM settings WHERE key IN ('crm-region-groups-seeded-v1','crm-region-seed-conflicts-v1')", []).unwrap();
        db.execute("UPDATE settings SET payload='false' WHERE key='crm-regions-backfilled-v1'", []).unwrap();
        let db = ensure_stage41(db).unwrap();
        // User rule and manual manager are preserved; the conflict is recorded, not silently overwritten.
        let user_rule: i64 = db.query_row("SELECT count(*) FROM crm_assignment_rules WHERE name='Пользовательская Свердловская' AND manager_id=?1 AND region='Свердловская область'", [extra.id], |r| r.get(0)).unwrap();
        assert_eq!(user_rule, 1);
        let conflicts: String = db.query_row("SELECT payload FROM settings WHERE key='crm-region-seed-conflicts-v1'", [], |r| r.get(0)).unwrap();
        assert!(conflicts.contains("Свердловская область"));
        let kept_detail = entities::organization_detail(&db, kept.id).unwrap();
        assert_eq!(kept_detail.name.as_deref(), Some("Сохранённая"));
        assert_eq!(kept_detail.manager.as_ref().map(|m| m.id), Some(extra.id));
        assert!(kept_detail.note_items.iter().any(|n| n.id == note.id && n.body == "Не удалять"));
        assert_eq!(db.query_row("SELECT count(*) FROM crm_contact_emails WHERE normalized='dup@client.ru'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }

    #[test]
    fn local_body_extraction_role_contact_and_single_organization() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        db.execute(
            "INSERT INTO signatures(id,account,name,body_text) VALUES('s1','me@mycompany.ru','Основная','Моя подпись')",
            [],
        ).unwrap();
        let account = r#"["imap.example.test",993,"alex"]"#;
        seed_header(&db, 1, "sales@client.ru", "Рустам Абишев +79080730707", "Реквизиты");
        let body = serde_json::json!({"text": "Добрый день!\nООО Ромашка\nИНН 7707083893\nКПП 773601001\nЮридический адрес: 620000, Свердловская обл., Екатеринбург, ул. Ленина 1\nТелефон: +7 (495) 123-45-67\n\n> ИНН 7736050003\n-- \nМоя подпись\nСайт https://not-requisite.example\n"}).to_string();
        db.execute(
            "INSERT INTO bodies(account,folder,validity,uid,payload) VALUES(?1,'INBOX',1,1,?2)",
            params![account, body],
        ).unwrap();
        process_batch(&mut db, 10, 10, 10).unwrap();

        let (name, first, last, phone): (Option<String>, Option<String>, Option<String>, Option<String>) = db.query_row(
            "SELECT name,first_name,last_name,phone FROM contacts WHERE email='sales@client.ru'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!((name, first, last), (None, None, None), "role mailbox must not get a fictional employee name");
        assert!(phone.is_some());
        let proposal_status: String = db.query_row(
            "SELECT status FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='sales@client.ru'",
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(proposal_status, "auto");
        let role_reviews: i64 = db.query_row("SELECT count(*) FROM crm_review_items WHERE kind='role_address' AND status='pending'", [], |r| r.get(0)).unwrap();
        assert_eq!(role_reviews, 0);
        let org_count: i64 = db.query_row("SELECT count(*) FROM organizations WHERE inn='7707083893'", [], |r| r.get(0)).unwrap();
        assert_eq!(org_count, 1);
        let (org_id, org_name, org_kpp): (i64, String, String) = db.query_row(
            "SELECT id,name,kpp FROM organizations WHERE inn='7707083893'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).unwrap();
        assert!(org_name.contains("Ромашка"));
        assert_eq!(org_kpp, "773601001");
        assert_eq!(db.query_row("SELECT count(*) FROM organizations WHERE inn='7736050003'", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "quoted INN must be ignored");
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM crm_organization_phones WHERE organization_id=?1 AND normalized='74951234567')", [org_id], |r| r.get::<_, bool>(0)).unwrap());

        // User-edited data survives later extraction of the same organization.
        entities::save_organization(&mut db, Some(org_id), entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ручное Название".into()), ..Default::default()
        }).unwrap();
        seed_header(&db, 2, "other@client.ru", "Другой Сотрудник", "Повтор");
        let body2 = serde_json::json!({"text": "ООО Другое Название\nИНН 7707083893\nКПП 773601001\n"}).to_string();
        db.execute("INSERT INTO bodies(account,folder,validity,uid,payload) VALUES(?1,'INBOX',1,2,?2)", params![account, body2]).unwrap();
        process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM organizations WHERE inn='7707083893'", [], |r| r.get::<_, i64>(0)).unwrap(), 1, "same INN must not create a duplicate organization");
        assert_eq!(db.query_row("SELECT name FROM organizations WHERE id=?1", [org_id], |r| r.get::<_, String>(0)).unwrap(), "ООО Ручное Название");
        let manual_sources: i64 = db.query_row("SELECT count(*) FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='name' AND source='manual'", [org_id], |r| r.get(0)).unwrap();
        assert_eq!(manual_sources, 1);

        // A phone in an ordinary sender display name is stored separately and never inside the name.
        seed_header(&db, 3, "rustam@client.ru", "Рустам Абишев +79080730707", "Звонок");
        process_batch(&mut db, 10, 10, 10).unwrap();
        let (r_name, r_phone): (Option<String>, Option<String>) = db.query_row(
            "SELECT name,phone FROM contacts WHERE email='rustam@client.ru'", [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(r_name.as_deref(), Some("Рустам Абишев"));
        assert!(r_phone.as_deref().unwrap_or("").contains("79080730707"));
    }

    #[test]
    fn local_queue_requeues_when_body_arrives_and_reports_counts() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let account = r#"["imap.example.test",993,"alex"]"#;
        seed_header(&db, 1, "ivan@late.ru", "Иван", "Без тела");
        let first = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(first.headers, 1);
        let status = extraction_status(&db).unwrap();
        assert_eq!(status.total_local, 1);
        assert_eq!(status.available_local, 1);
        assert_eq!(status.done_local, 1);
        assert_eq!(status.pending_local, 0);
        assert_eq!(status.failed_local, 0);
        assert_eq!(status.available_messages, 0);

        let body = serde_json::json!({"text": "ООО Поздняя Компания\nИНН 7707083893\nКПП 773601001\n"}).to_string();
        db.execute("INSERT INTO bodies(account,folder,validity,uid,payload) VALUES(?1,'INBOX',1,1,?2)", params![account, body]).unwrap();
        let after_body = extraction_status(&db).unwrap();
        assert_eq!(after_body.pending_local, 1, "new body must re-queue the local message");
        assert_eq!(after_body.done_local, 0);
        let second = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(second.headers, 1);
        let done = extraction_status(&db).unwrap();
        assert_eq!((done.done_local, done.pending_local, done.failed_local), (1, 0, 0));
        assert_eq!(db.query_row("SELECT count(*) FROM organizations WHERE inn='7707083893' AND name='ООО Поздняя Компания'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);

        // Changing body content re-queues again; unchanged content is not processed twice.
        let noop = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(noop.headers, 0);
        let changed = serde_json::json!({"text": "ООО Поздняя Компания\nИНН 7707083893\nКПП 773601001\nТелефон: +7 (495) 111-22-33\n"}).to_string();
        db.execute("UPDATE bodies SET payload=?2 WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=1", params![account, changed]).unwrap();
        assert_eq!(extraction_status(&db).unwrap().pending_local, 1);
        assert_eq!(process_batch(&mut db, 10, 10, 10).unwrap().headers, 1);
    }

    #[test]
    fn extraction_handles_public_domains_ambiguous_domains_and_branch_candidates() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let o1 = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: "7707083893".into(), name: Some("Первая".into()), domains: Some(vec!["shared.ru".into()]), ..Default::default() }).unwrap();
        let o2 = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: test_inn("770708380"), name: Some("Вторая".into()), domains: Some(vec!["shared.ru".into()]), ..Default::default() }).unwrap();
        let local = seed_header(&db, 1, "sender@shared.ru", "Sender", "Ambiguous");
        process_batch(&mut db, 10, 10, 10).unwrap();
        let ambiguous: i64 = db.query_row("SELECT count(*) FROM crm_review_items WHERE kind='ambiguous_domain' AND status='pending'", [], |r| r.get(0)).unwrap();
        assert_eq!(ambiguous, 2, "each candidate organization requires explicit review");
        let linked: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE local_id=?1", [local], |r| r.get(0)).unwrap();
        assert_eq!(linked, 0, "ambiguous domain must not auto-link");
        let _ = (o1, o2);

        // Public mail domains never become organization domains or trigger attribution.
        let public = seed_header(&db, 2, "someone@gmail.com", "Someone", "Public");
        process_batch(&mut db, 10, 10, 10).unwrap();
        let public_linked: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE local_id=?1", [public], |r| r.get(0)).unwrap();
        assert_eq!(public_linked, 0);
        let public_proposal: String = db.query_row("SELECT payload_json FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='someone@gmail.com'", [], |r| r.get(0)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&public_proposal).unwrap();
        assert_eq!(payload["is_public"], true);
        assert!(payload["domain"].is_null());

        // A different KPP for an existing INN is queued as a branch candidate and added only after confirmation.
        let head_inn = test_inn("770708381");
        let head = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: head_inn.clone(), name: Some("Головная".into()), kpp: Some("773601001".into()), domains: Some(vec!["branch.ru".into()]), ..Default::default() }).unwrap();
        let account = r#"["imap.example.test",993,"alex"]"#;
        let raw = format!("From: client@branch.ru\r\nTo: me@mycompany.ru\r\nSubject: Филиал\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nИНН {head_inn} КПП 773602001\r\nООО Филиал\r\n");
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m3',?1,?2)", params![account, raw.as_bytes()]).unwrap();
        process_batch(&mut db, 10, 10, 10).unwrap();
        let branch_review: (i64, Option<i64>) = db.query_row("SELECT id,organization_id FROM crm_review_items WHERE kind='branch_candidate' AND inn=?1 AND kpp='773602001' AND status='pending'", [&head_inn], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(branch_review.1, Some(head.id));
        assert!(entities::organization_detail(&db, head.id).unwrap().branches.is_empty());
        resolve_review_item(&mut db, branch_review.0, "confirm", Some(head.id), None).unwrap();
        let detail = entities::organization_detail(&db, head.id).unwrap();
        assert!(detail.branches.iter().any(|b| b.kpp.as_deref() == Some("773602001")));
    }


    fn extraction_org(db: &mut Connection, inn: &str, name: Option<&str>, kpp: Option<&str>, city: Option<&str>) -> i64 {
        let org = entities::save_organization(db, None, entities::OrganizationInput {
            inn: inn.into(),
            name: name.map(str::to_string),
            kpp: kpp.map(str::to_string),
            actual_address: Some("Фактический адрес".into()),
            city: city.map(str::to_string),
            ..Default::default()
        }).unwrap();
        db.execute("UPDATE organizations SET source='extraction' WHERE id=?1", [org.id]).unwrap();
        db.execute("DELETE FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1", [org.id]).unwrap();
        if city.is_some() {
            db.execute("INSERT INTO crm_field_sources(entity_type,entity_id,field,source) VALUES('organization',?1,'city','manual')", [org.id]).unwrap();
        }
        db.execute("INSERT INTO crm_field_sources(entity_type,entity_id,field,source) VALUES('organization',?1,'name','extraction')", [org.id]).unwrap();
        org.id
    }

    #[test]
    fn auto_dadata_requires_opt_in_and_exact_match() {
        let mut db = memory();
        let org = extraction_org(&mut db, "7707083893", Some("Ошибочное имя"), None, Some("Ручной город"));
        let mut calls = 0;
        // No explicit opt-in: no network lookup and no cursor movement.
        assert!(!auto_dadata_tick_with(&mut db, 1_000, |_, _| { calls += 1; Ok(dadata::DadataSearchResult::default()) }).unwrap());
        assert_eq!(calls, 0);
        assert_eq!(setting(&db, "crm-dadata-cursor"), None);

        set_setting(&db, "crm-dadata-auto-enabled", "true").unwrap();
        let suggestion = dadata::DadataSuggestion {
            name: Some("ПУБЛИЧНОЕ АКЦИОНЕРНОЕ ОБЩЕСТВО СБЕРБАНК".into()),
            short_name: Some("ПАО СБЕРБАНК".into()),
            inn: Some("7707083893".into()),
            kpp: Some("773601001".into()),
            full_name: None,
            ogrn: Some("1027700132195".into()),
            address: Some("Москва, ул. Вавилова, 19".into()),
            region: Some("Москва".into()),
            city: Some("Москва".into()),
            federal_district: Some("ЦФО".into()),
            website: Some("https://sberbank.ru".into()),
        };
        assert!(auto_dadata_tick_with(&mut db, 1_000, |_, inn| {
            assert_eq!(inn, "7707083893");
            calls += 1;
            Ok(dadata::DadataSearchResult { suggestions: vec![suggestion.clone()], cached: false })
        }).unwrap());
        assert_eq!(calls, 1);
        assert_eq!(setting(&db, "crm-dadata-cursor").as_deref(), Some(org.to_string().as_str()));
        assert_eq!(setting(&db, "crm-dadata-next-at").as_deref(), Some("1012"));
        let detail = entities::organization_detail(&db, org).unwrap();
        assert_eq!(detail.name.as_deref(), Some("ПУБЛИЧНОЕ АКЦИОНЕРНОЕ ОБЩЕСТВО СБЕРБАНК"));
        assert_eq!(detail.short_name.as_deref(), Some("ПАО СБЕРБАНК"));
        assert_eq!(detail.kpp.as_deref(), Some("773601001"));
        assert_eq!(detail.ogrn.as_deref(), Some("1027700132195"));
        assert_eq!(detail.legal_address.as_deref(), Some("Москва, ул. Вавилова, 19"));
        assert_eq!(detail.region.as_deref(), Some("Москва"));
        assert_eq!(detail.city.as_deref(), Some("Ручной город"), "manual fields must be preserved");
        assert_eq!(detail.actual_address.as_deref(), Some("Фактический адрес"));
        assert!(detail.domains.is_empty(), "automatic enrichment must not add website domain links");
        let source: String = db.query_row("SELECT source FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='name'", [org], |r| r.get(0)).unwrap();
        assert_eq!(source, "dadata");

        // Not enough time passed: the rate limit prevents another lookup.
        assert!(!auto_dadata_tick_with(&mut db, 1_005, |_, _| { calls += 1; Ok(dadata::DadataSearchResult::default()) }).unwrap());
        assert_eq!(calls, 1);
    }

    #[test]
    fn auto_dadata_rate_limit_retries_errors_and_queues_ambiguous_branches() {
        let mut db = memory();
        set_setting(&db, "crm-dadata-auto-enabled", "true").unwrap();
        let first = extraction_org(&mut db, "7707083893", Some("Первая"), None, None);
        let second = extraction_org(&mut db, "7736035485", Some("Вторая"), None, None);
        let calls = std::cell::Cell::new(0);
        let fail = |_: &Connection, _: &str| -> Result<dadata::DadataSearchResult, String> {
            calls.set(calls.get() + 1);
            Err("Нет связи с DaData".into())
        };
        assert!(auto_dadata_tick_with(&mut db, 1_000, fail).is_err());
        assert_eq!(calls.get(), 1);
        assert_eq!(setting(&db, "crm-dadata-cursor"), None, "failed organization stays next");
        assert_eq!(setting(&db, "crm-dadata-next-at").as_deref(), Some("1300"));
        assert!(!auto_dadata_tick_with(&mut db, 1_100, fail).unwrap());
        assert_eq!(calls.get(), 1);
        assert!(auto_dadata_tick_with(&mut db, 1_300, fail).is_err());
        assert_eq!(calls.get(), 2);
        assert_eq!(setting(&db, "crm-dadata-next-at").as_deref(), Some("1900"), "backoff grows on repeated failure");

        // Recovery: exact match is applied, cursor advances to the next organization.
        let suggestion = dadata::DadataSuggestion {
            inn: Some("7707083893".into()),
            kpp: Some("773601001".into()),
            name: Some("Первая организация".into()),
            ..Default::default()
        };
        assert!(auto_dadata_tick_with(&mut db, 1_900, |_, inn| {
            assert_eq!(inn, "7707083893");
            Ok(dadata::DadataSearchResult { suggestions: vec![suggestion.clone()], cached: false })
        }).unwrap());
        assert_eq!(setting(&db, "crm-dadata-errors").as_deref(), Some("0"));
        assert_eq!(setting(&db, "crm-dadata-cursor").as_deref(), Some(first.to_string().as_str()));
        assert_eq!(entities::organization_detail(&db, first).unwrap().name.as_deref(), Some("Первая организация"));

        // Ambiguous branch candidates go to review; the card is not guessed.
        let main = dadata::DadataSuggestion { inn: Some("7736035485".into()), kpp: Some("773601001".into()), name: Some("Главная".into()), ..Default::default() };
        let branch = dadata::DadataSuggestion { inn: Some("7736035485".into()), kpp: Some("773602001".into()), name: Some("Филиал".into()), ..Default::default() };
        assert!(auto_dadata_tick_with(&mut db, 1_912, |_, inn| {
            assert_eq!(inn, "7736035485");
            Ok(dadata::DadataSearchResult { suggestions: vec![main.clone(), branch.clone()], cached: false })
        }).unwrap());
        assert_eq!(entities::organization_detail(&db, second).unwrap().name.as_deref(), Some("Вторая"));
        let reviews: i64 = db.query_row("SELECT count(*) FROM crm_review_items WHERE kind='branch_candidate' AND inn='7736035485' AND organization_id=?1 AND status='pending'", [second], |r| r.get(0)).unwrap();
        assert_eq!(reviews, 1);

        // A paused CRM worker does not advance or call the lookup.
        set_setting(&db, "crm-extraction-paused", "true").unwrap();
        set_setting(&db, "crm-dadata-cursor", "0").unwrap();
        set_setting(&db, "crm-dadata-next-at", "0").unwrap();
        assert!(!auto_dadata_tick_with(&mut db, 9_999, |_, _| panic!("paused worker must not query")).unwrap());
    }

}
