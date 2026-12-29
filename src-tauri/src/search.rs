//! Stage 3 extended search over the existing SQLite/FTS index and recipient autocomplete.
use super::*;
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchFilters {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub recipient: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub attachment_name: String,
    #[serde(default)]
    pub attachment_type: String,
    #[serde(default)]
    pub has_attachment: Option<bool>,
    #[serde(default)]
    pub date_from: Option<i64>,
    #[serde(default)]
    pub date_to: Option<i64>,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub labels: Vec<i64>,
    #[serde(default)]
    pub unread: Option<bool>,
    #[serde(default)]
    pub starred: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct CrmSearchOrg {
    pub id: i64,
    pub inn: String,
    pub name: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct CrmSearchContact {
    pub id: i64,
    pub email: String,
    pub name: Option<String>,
    pub position: Option<String>,
    pub organization: Option<String>,
}

#[derive(Serialize)]
pub(super) struct SearchPage {
    pub items: Vec<UnifiedMailItem>,
    pub next_cursor: Option<UnifiedMailCursor>,
    pub unindexed_bodies: i64,
    pub crm_organizations: Vec<CrmSearchOrg>,
    pub crm_contacts: Vec<CrmSearchContact>,
    pub sources: Vec<SearchDocumentSource>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchDocumentSource {
    pub account_key: String,
    pub folder: String,
    pub validity: u32,
    pub uid: u32,
    pub message_id: String,
    pub attachment_id: i64,
    pub filename: String,
    pub document_id: i64,
    pub extraction_id: i64,
    pub extractor: String,
    pub kind: String,
    pub locator: serde_json::Value,
    pub excerpt: String,
}

pub(super) fn filters_active(q: &str, f: &SearchFilters) -> bool {
    !q.trim().is_empty()
        || !f.query.trim().is_empty()
        || !f.subject.trim().is_empty()
        || !f.sender.trim().is_empty()
        || !f.recipient.trim().is_empty()
        || !f.body.trim().is_empty()
        || !f.attachment_name.trim().is_empty()
        || !f.attachment_type.trim().is_empty()
        || f.has_attachment.is_some()
        || f.date_from.is_some()
        || f.date_to.is_some()
        || f.account.as_deref().map(|v| !v.is_empty()).unwrap_or(false)
        || !f.folder.trim().is_empty()
        || !f.labels.is_empty()
        || f.unread.is_some()
        || f.starred.is_some()
}

fn fts_query(input: &str, column: Option<&str>) -> Option<String> {
    let normalized = normalized_phrase(input);
    let terms: Vec<String> = normalized
        .split_whitespace()
        .filter(|s| s.chars().any(|c| c.is_alphanumeric()))
        .map(|s| {
            let escaped = s.replace('"', "\"\"");
            // Numeric invoice parts match whole tokens only: `11036` must not find `110360`.
            if s.chars().all(|c| c.is_ascii_digit()) {
                format!("\"{escaped}\"")
            } else {
                format!("\"{escaped}\"*")
            }
        })
        .collect();
    if terms.is_empty() {
        return None;
    }
    match column {
        Some(col) => Some(
            terms
                .iter()
                .map(|t| format!("{col}:{t}"))
                .collect::<Vec<_>>()
                .join(" AND "),
        ),
        None => Some(format!("({})", terms.join(" AND "))),
    }
}

fn like_contains(col: &str) -> String {
    format!("instr(barabachka_lower(coalesce({col},'')),barabachka_lower(?))>0")
}

fn is_numeric_query(input: &str) -> bool {
    let value = input.trim();
    !value.is_empty() && value.chars().all(|c| c.is_ascii_digit())
}

/// Invoice variants `11036`, `УТ-11036` and `УТ 11036` share the same normalized tokens.
fn normalized_phrase(input: &str) -> String {
    input
        .trim()
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn norm_sql(expr: &str) -> String {
    let mut sql = format!("barabachka_lower(coalesce({expr},''))");
    for ch in ["-", "–", "—", "_", ".", "/", ",", ":", ";", "(", ")", "+", "№", "@"] {
        sql = format!("replace({sql},'{ch}',' ')");
    }
    for _ in 0..4 {
        sql = format!("replace({sql},'  ',' ')");
    }
    format!("(' ' || trim({sql}) || ' ')")
}

fn query_token_match(expr: &str, numeric: bool) -> String {
    if numeric {
        format!("instr({},' '||?||' ')>0", norm_sql(expr))
    } else {
        format!("instr(barabachka_lower(coalesce({expr},'')),barabachka_lower(?))>0")
    }
}

fn fts_phrase_query(input: &str) -> Option<String> {
    let normalized = normalized_phrase(input);
    let tokens: Vec<String> = normalized
        .split_whitespace()
        .map(|token| format!("\"{}\"", token.replace('"', "\"\"")))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(format!("body:{}", tokens.join(" ")))
    }
}

/// The query runs over `local_headers`/`local_mail`/`mail_search` and never loads the archive into UI memory.
pub(super) fn crm_search_hits(db: &Connection, query: &str, limit: i64) -> Result<(Vec<CrmSearchOrg>, Vec<CrmSearchContact>), String> {
    let q = query.trim().to_lowercase();
    let digits: String = query.chars().filter(|c| c.is_ascii_digit()).collect();
    let phone = if digits.len() >= 5 { crate::crm::normalize_phone(&digits) } else { String::new() };
    let mut org_stmt = db.prepare(
        "SELECT o.id,o.inn,coalesce(o.name,o.short_name),o.city,o.region
         FROM organizations o
         WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations so WHERE so.id=o.id)
           AND (instr(barabachka_lower(coalesce(o.name,'')),?1)>0
             OR instr(barabachka_lower(coalesce(o.short_name,'')),?1)>0
             OR (?2<>'' AND (instr(o.inn,?2)>0 OR instr(coalesce(o.kpp,''),?2)>0 OR instr(coalesce(o.ogrn,''),?2)>0))
             OR instr(barabachka_lower(coalesce(o.city,'')),?1)>0 OR instr(barabachka_lower(coalesce(o.region,'')),?1)>0
             OR instr(barabachka_lower(coalesce(o.website,'')),?1)>0
             OR EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=o.id AND instr(d.domain,?1)>0)
             OR EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND instr(e.normalized,?1)>0)
             OR EXISTS(SELECT 1 FROM crm_organization_phones p WHERE p.organization_id=o.id AND ?3<>'' AND instr(p.normalized,?3)>0)
             OR EXISTS(SELECT 1 FROM crm_verified_contact_links oc JOIN crm_contact_emails ce ON ce.contact_id=oc.contact_id WHERE oc.organization_id=o.id AND instr(ce.normalized,?1)>0)
             OR EXISTS(SELECT 1 FROM crm_verified_contact_links oc JOIN crm_contact_phones cp ON cp.contact_id=oc.contact_id WHERE oc.organization_id=o.id AND ?3<>'' AND instr(cp.normalized,?3)>0))
         ORDER BY (o.inn=?2) DESC, (lower(coalesce(o.name,'')) LIKE ?1 || '%') DESC, barabachka_lower(coalesce(o.name,'')) LIMIT ?4"
    ).map_err(|e| e.to_string())?;
    let orgs = org_stmt.query_map(params![q, digits, phone, limit], |r| Ok(CrmSearchOrg {
        id: r.get(0)?, inn: r.get(1)?, name: r.get(2)?, city: r.get(3)?, region: r.get(4)?,
    })).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    let mut c_stmt = db.prepare(
        "SELECT c.id,c.email,coalesce(c.name,c.last_name,c.first_name),c.position,
                (SELECT o.name FROM crm_verified_contact_links oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=c.id AND o.archived_at IS NULL AND o.merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations so WHERE so.id=o.id) ORDER BY (o.name IS NULL),o.id LIMIT 1)
         FROM contacts c
         WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL
           AND (instr(barabachka_lower(coalesce(c.last_name,'')),?1)>0
             OR instr(barabachka_lower(coalesce(c.first_name,'')),?1)>0
             OR instr(barabachka_lower(coalesce(c.middle_name,'')),?1)>0
             OR instr(barabachka_lower(coalesce(c.name,'')),?1)>0
             OR instr(barabachka_lower(coalesce(c.position,'')),?1)>0
             OR instr(lower(trim(c.email)),?1)>0
             OR EXISTS(SELECT 1 FROM crm_contact_emails e WHERE e.contact_id=c.id AND instr(e.normalized,?1)>0)
             OR EXISTS(SELECT 1 FROM crm_contact_phones p WHERE p.contact_id=c.id AND ?3<>'' AND instr(p.normalized,?3)>0)
             OR EXISTS(SELECT 1 FROM crm_verified_contact_links oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=c.id AND o.archived_at IS NULL AND o.merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations so WHERE so.id=o.id) AND (instr(barabachka_lower(coalesce(o.name,'')),?1)>0 OR (?2<>'' AND instr(o.inn,?2)>0))))
         ORDER BY (instr(lower(trim(c.email)),?1)>0) DESC, c.last_interaction_at DESC, c.id LIMIT ?4"
    ).map_err(|e| e.to_string())?;
    let contacts = c_stmt.query_map(params![q, digits, phone, limit], |r| Ok(CrmSearchContact {
        id: r.get(0)?, email: r.get(1)?, name: r.get(2)?, position: r.get(3)?, organization: r.get(4)?,
    })).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    Ok((orgs, contacts))
}

/// Exact match condition over extracted document content and structured invoice data.
/// Six `?` placeholders are always emitted (block text, cell text, invoice number,
/// buyer INN, buyer KPP, OCR page text).
fn document_match_condition(alias: &str, q_numeric: bool) -> String {
    format!(
        "(EXISTS(SELECT 1 FROM mail_locations ml \
         JOIN attachments a ON a.message_id=ml.message_id \
         JOIN documents d ON d.attachment_id=a.id \
         JOIN document_extractions e ON e.document_id=d.id AND e.status='completed' \
         WHERE ml.account={alias}.account AND ml.folder={alias}.folder AND ml.validity={alias}.validity AND ml.uid={alias}.uid AND (\
           EXISTS(SELECT 1 FROM document_blocks b WHERE b.extraction_id=e.id AND {block}) \
           OR EXISTS(SELECT 1 FROM document_tables t JOIN document_cells c ON c.table_id=t.id WHERE t.extraction_id=e.id AND {cell}) \
           OR EXISTS(SELECT 1 FROM invoice_sources s \
             JOIN invoice_revisions r ON r.id=s.revision_id \
             JOIN invoices i ON i.id=r.invoice_id \
             JOIN organizations o ON o.id=r.buyer_id \
             WHERE s.message_id=ml.message_id AND s.attachment_id=a.id AND ({number} OR {inn} OR {kpp}))\
         )) OR EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id \
         JOIN documents d ON d.attachment_id=a.id \
         JOIN ocr_runs orun ON orun.document_id=d.id AND orun.status='completed' \
         JOIN ocr_pages p ON p.run_id=orun.id AND p.status<>'rejected' \
         WHERE ml.account={alias}.account AND ml.folder={alias}.folder AND ml.validity={alias}.validity AND ml.uid={alias}.uid AND {ocr}))",
        block = query_token_match("b.text", q_numeric),
        cell = query_token_match("coalesce(c.raw_text,'')", q_numeric),
        number = query_token_match("i.number", q_numeric),
        inn = query_token_match("coalesce(o.inn,'')", q_numeric),
        kpp = query_token_match("coalesce(r.buyer_kpp,'')", q_numeric),
        ocr = query_token_match("coalesce(p.text,'')", q_numeric),
    )
}

fn document_sources_for_message(
    db: &Connection,
    account: &str,
    folder: &str,
    validity: u32,
    uid: u32,
    message_id: &str,
    q: &str,
    q_numeric: bool,
) -> Result<Vec<SearchDocumentSource>, String> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut push = |source: SearchDocumentSource| {
        let key = format!("{}|{}|{}|{}", source.attachment_id, source.extraction_id, source.kind, source.locator);
        if seen.insert(key) && out.len() < 8 {
            out.push(source);
        }
    };
    let block_value = if q_numeric { normalized_phrase(q) } else { q.trim().to_string() };
    {
        let sql = format!(
            "SELECT a.id,a.filename,d.id,e.id,e.extractor,b.kind,b.locator_json,b.text \
             FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id \
             JOIN documents d ON d.attachment_id=a.id \
             JOIN document_extractions e ON e.document_id=d.id AND e.status='completed' \
             JOIN document_blocks b ON b.extraction_id=e.id \
             WHERE ml.account=?1 AND ml.folder=?2 AND ml.validity=?3 AND ml.uid=?4 AND {} \
             ORDER BY e.id DESC,b.ordinal LIMIT 4",
            query_token_match("b.text", q_numeric)
        );
        let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![account, folder, validity, uid, block_value], |r| {
            Ok((
                r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?,
                r.get::<_, String>(6)?, r.get::<_, String>(7)?,
            ))
        }).map_err(|e| e.to_string())?;
        for row in rows {
            let (attachment_id, filename, document_id, extraction_id, extractor, kind, locator, text) = row.map_err(|e| e.to_string())?;
            let locator: serde_json::Value = serde_json::from_str(&locator).unwrap_or_else(|_| serde_json::json!({}));
            push(SearchDocumentSource {
                account_key: account.into(), folder: folder.into(), validity, uid, message_id: message_id.into(),
                attachment_id, filename, document_id, extraction_id, extractor, kind,
                locator, excerpt: text.chars().take(240).collect(),
            });
        }
    }
    {
        let sql = format!(
            "SELECT a.id,a.filename,d.id,e.id,e.extractor,t.locator_json,c.row_index,c.column_index,coalesce(c.raw_text,'') \
             FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id \
             JOIN documents d ON d.attachment_id=a.id \
             JOIN document_extractions e ON e.document_id=d.id AND e.status='completed' \
             JOIN document_tables t ON t.extraction_id=e.id \
             JOIN document_cells c ON c.table_id=t.id \
             WHERE ml.account=?1 AND ml.folder=?2 AND ml.validity=?3 AND ml.uid=?4 AND {} \
             ORDER BY e.id DESC,c.row_index LIMIT 4",
            query_token_match("coalesce(c.raw_text,'')", q_numeric)
        );
        let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![account, folder, validity, uid, block_value], |r| {
            Ok((
                r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?, r.get::<_, i64>(7)?, r.get::<_, String>(8)?,
            ))
        }).map_err(|e| e.to_string())?;
        for row in rows {
            let (attachment_id, filename, document_id, extraction_id, extractor, table_locator, row_index, column_index, text) = row.map_err(|e| e.to_string())?;
            let table_locator: serde_json::Value = serde_json::from_str(&table_locator).unwrap_or_else(|_| serde_json::json!({}));
            push(SearchDocumentSource {
                account_key: account.into(), folder: folder.into(), validity, uid, message_id: message_id.into(),
                attachment_id, filename, document_id, extraction_id, extractor, kind: "cell".into(),
                locator: serde_json::json!({"table": table_locator, "row": row_index, "column": column_index}),
                excerpt: text.chars().take(240).collect(),
            });
        }
    }
    {
        let sql = format!(
            "SELECT a.id,a.filename,d.id,e.id,e.extractor,i.number,r.invoice_date,o.inn,coalesce(r.buyer_kpp,''),r.total_minor \
             FROM mail_locations ml JOIN invoice_sources s ON s.message_id=ml.message_id AND s.attachment_id IN (SELECT a2.id FROM attachments a2 WHERE a2.message_id=ml.message_id) \
             JOIN attachments a ON a.id=s.attachment_id JOIN documents d ON d.attachment_id=a.id \
             JOIN document_extractions e ON e.document_id=d.id AND e.status='completed' \
             JOIN invoice_revisions r ON r.id=s.revision_id JOIN invoices i ON i.id=r.invoice_id \
             JOIN organizations o ON o.id=r.buyer_id \
             WHERE ml.account=?1 AND ml.folder=?2 AND ml.validity=?3 AND ml.uid=?4 AND ({number} OR {inn} OR {kpp}) \
             ORDER BY r.id DESC LIMIT 3",
            number = query_token_match("i.number", q_numeric),
            inn = query_token_match("coalesce(o.inn,'')", q_numeric),
            kpp = query_token_match("coalesce(r.buyer_kpp,'')", q_numeric),
        );
        let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![account, folder, validity, uid, block_value, block_value, block_value], |r| {
            Ok((
                r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?,
                r.get::<_, String>(6)?, r.get::<_, String>(7)?, r.get::<_, String>(8)?,
                r.get::<_, i64>(9)?,
            ))
        }).map_err(|e| e.to_string())?;
        for row in rows {
            let (attachment_id, filename, document_id, extraction_id, extractor, number, date, inn, kpp, total) = row.map_err(|e| e.to_string())?;
            push(SearchDocumentSource {
                account_key: account.into(), folder: folder.into(), validity, uid, message_id: message_id.into(),
                attachment_id, filename, document_id, extraction_id, extractor, kind: "invoice".into(),
                locator: serde_json::json!({"invoice_number": number, "invoice_date": date, "buyer_inn": inn, "buyer_kpp": kpp, "total_minor": total}),
                excerpt: format!("Счёт №{number} от {date}"),
            });
        }
    }
    {
        let sql = format!(
            "SELECT a.id,a.filename,d.id,min(orun.id),orun.engine,p.id,p.page_number,p.rotation,p.confidence,p.status,p.text \
             FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id \
             JOIN documents d ON d.attachment_id=a.id \
             JOIN ocr_runs orun ON orun.document_id=d.id AND orun.status='completed' \
             JOIN ocr_pages p ON p.run_id=orun.id AND p.status<>'rejected' \
             WHERE ml.account=?1 AND ml.folder=?2 AND ml.validity=?3 AND ml.uid=?4 AND {} \
             GROUP BY p.id ORDER BY max(orun.id) DESC,p.page_number LIMIT 4",
            query_token_match("coalesce(p.text,'')", q_numeric)
        );
        let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![account, folder, validity, uid, block_value], |r| {
            Ok((
                r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?, r.get::<_, i64>(7)?, r.get::<_, Option<f64>>(8)?,
                r.get::<_, String>(9)?, r.get::<_, String>(10)?,
            ))
        }).map_err(|e| e.to_string())?;
        for row in rows {
            let (attachment_id, filename, document_id, extraction_id, extractor, page_id, page_number, rotation, confidence, status, text) = row.map_err(|e| e.to_string())?;
            push(SearchDocumentSource {
                account_key: account.into(), folder: folder.into(), validity, uid, message_id: message_id.into(),
                attachment_id, filename, document_id, extraction_id, extractor, kind: "ocr".into(),
                locator: serde_json::json!({"page": page_number, "rotation": rotation, "confidence": confidence, "status": status, "page_id": page_id}),
                excerpt: text.chars().take(240).collect(),
            });
        }
    }
    Ok(out)
}

pub(super) fn search_cache_extended(
    db: &Connection,
    accounts: &[MailPageAccount],
    query: &str,
    filters: Option<&SearchFilters>,
    cursor: Option<&UnifiedMailCursor>,
    limit: u32,
) -> Result<SearchPage, String> {
    let size = limit.clamp(1, 500) as usize;
    let defaults = SearchFilters::default();
    let f = filters.unwrap_or(&defaults);
    let q = if query.trim().is_empty() {
        f.query.trim()
    } else {
        query.trim()
    };
    if !filters_active(q, f) {
        return Ok(SearchPage {
            items: Vec::new(),
            next_cursor: None,
            unindexed_bodies: 0,
            crm_organizations: Vec::new(),
            crm_contacts: Vec::new(),
            sources: Vec::new(),
        });
    }
    let keys: Vec<String> = accounts
        .iter()
        .map(|a| serde_json::json!([a.host, a.port, a.login]).to_string())
        .collect();
    let logins: HashMap<String, String> = keys
        .iter()
        .cloned()
        .zip(accounts.iter().map(|a| a.login.clone()))
        .collect();
    let keys_json = serde_json::to_string(&keys).map_err(|e| e.to_string())?;

    let mut values: Vec<Value> = vec![Value::Text(keys_json.clone())];
    let mut sql = String::from(
        "SELECT h.payload,h.account,h.folder,h.validity,h.uid,coalesce(json_extract(h.payload,'$.starred'),0) AS starred,h.date_utc \
         FROM local_headers h JOIN local_mail l ON l.id=h.id \
         WHERE h.account IN (SELECT value FROM json_each(?))",
    );
    if let Some(account) = f
        .account
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        sql.push_str(" AND h.account=?");
        values.push(Value::Text(account.to_string()));
    }
    if !f.folder.trim().is_empty() {
        sql.push_str(" AND l.local_folder=?");
        values.push(Value::Text(f.folder.trim().to_string()));
    }
    if !f.subject.trim().is_empty() {
        sql.push_str(" AND ");
        sql.push_str(&like_contains("json_extract(h.payload,'$.subject')"));
        values.push(Value::Text(f.subject.trim().to_string()));
    }
    if !f.sender.trim().is_empty() {
        sql.push_str(" AND (instr(barabachka_lower(coalesce(json_extract(h.payload,'$.sender'),'')),barabachka_lower(?))>0 OR instr(barabachka_lower(coalesce(json_extract(h.payload,'$.address'),'')),barabachka_lower(?))>0)");
        values.push(Value::Text(f.sender.trim().to_string()));
        values.push(Value::Text(f.sender.trim().to_string()));
    }
    if !f.recipient.trim().is_empty() {
        sql.push_str(" AND (");
        for (i, key) in ["$.to", "$.cc", "$.reply_to"].iter().enumerate() {
            if i > 0 {
                sql.push_str(" OR ");
            }
            sql.push_str(&format!(
                "EXISTS(SELECT 1 FROM json_each(coalesce(json_extract(h.payload,'{}'),'[]')) r WHERE instr(barabachka_lower(r.value),barabachka_lower(?))>0)",
                key
            ));
            values.push(Value::Text(f.recipient.trim().to_string()));
        }
        sql.push_str(")");
    }
    let q_numeric = is_numeric_query(q);
    let q_phrase = normalized_phrase(q);
    if !q.is_empty() {
        if let Some(fts) = fts_query(q, None) {
            sql.push_str(" AND ((h.account,h.folder,h.validity,h.uid) IN (SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?)");
            values.push(Value::Text(fts));
            let attachment_match = |col: &str| query_token_match(col, q_numeric);
            sql.push_str(&format!(" OR EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id WHERE ml.account=h.account AND ml.folder=h.folder AND ml.validity=h.validity AND ml.uid=h.uid AND {})", attachment_match("a.filename")));
            values.push(Value::Text(if q_numeric { q_phrase.clone() } else { q.to_string() }));
            sql.push_str(&format!(" OR EXISTS(SELECT 1 FROM remote_mime_parts rp WHERE rp.account=h.account AND rp.folder=h.folder AND rp.validity=h.validity AND rp.uid=h.uid AND rp.is_attachment=1 AND {})", attachment_match("coalesce(rp.filename,'')")));
            values.push(Value::Text(if q_numeric { q_phrase.clone() } else { q.to_string() }));
            for key in ["$.to", "$.cc", "$.reply_to"] {
                sql.push_str(&format!(" OR EXISTS(SELECT 1 FROM json_each(coalesce(json_extract(h.payload,'{}'),'[]')) r WHERE {})", key, query_token_match("r.value", q_numeric)));
                values.push(Value::Text(if q_numeric { q_phrase.clone() } else { q.to_string() }));
            }
            sql.push_str(&format!(" OR {}", document_match_condition("h", q_numeric)));
            for _ in 0..6 {
                values.push(Value::Text(if q_numeric { q_phrase.clone() } else { q.to_string() }));
            }
            sql.push_str(")");
        } else {
            sql.push_str(" AND 0");
        }
    }
    if !f.body.trim().is_empty() {
        match fts_query(f.body.trim(), Some("body")) {
            Some(fts) => {
                sql.push_str(" AND (h.account,h.folder,h.validity,h.uid) IN (SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?)");
                values.push(Value::Text(fts));
            }
            None => sql.push_str(" AND 0"),
        }
    }
    if !f.attachment_name.trim().is_empty() {
        sql.push_str(" AND (EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id WHERE ml.account=h.account AND ml.folder=h.folder AND ml.validity=h.validity AND ml.uid=h.uid AND instr(barabachka_lower(a.filename),barabachka_lower(?))>0) OR EXISTS(SELECT 1 FROM remote_mime_parts rp WHERE rp.account=h.account AND rp.folder=h.folder AND rp.validity=h.validity AND rp.uid=h.uid AND rp.is_attachment=1 AND instr(barabachka_lower(coalesce(rp.filename,'')),barabachka_lower(?))>0))");
        values.push(Value::Text(f.attachment_name.trim().to_string()));
        values.push(Value::Text(f.attachment_name.trim().to_string()));
    }
    if !f.attachment_type.trim().is_empty() {
        sql.push_str(" AND (EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id WHERE ml.account=h.account AND ml.folder=h.folder AND ml.validity=h.validity AND ml.uid=h.uid AND (instr(barabachka_lower(a.mime_type),barabachka_lower(?))>0 OR instr(barabachka_lower(a.filename),barabachka_lower(?))>0)) OR EXISTS(SELECT 1 FROM remote_mime_parts rp WHERE rp.account=h.account AND rp.folder=h.folder AND rp.validity=h.validity AND rp.uid=h.uid AND rp.is_attachment=1 AND (instr(barabachka_lower(rp.mime_type),barabachka_lower(?))>0 OR instr(barabachka_lower(coalesce(rp.filename,'')),barabachka_lower(?))>0)))");
        for _ in 0..4 {
            values.push(Value::Text(f.attachment_type.trim().to_string()));
        }
    }
    if let Some(has) = f.has_attachment {
        if has {
            sql.push_str(" AND (EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id WHERE ml.account=h.account AND ml.folder=h.folder AND ml.validity=h.validity AND ml.uid=h.uid) OR EXISTS(SELECT 1 FROM remote_mime_parts rp WHERE rp.account=h.account AND rp.folder=h.folder AND rp.validity=h.validity AND rp.uid=h.uid AND rp.is_attachment=1))");
        } else {
            sql.push_str(" AND NOT EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id WHERE ml.account=h.account AND ml.folder=h.folder AND ml.validity=h.validity AND ml.uid=h.uid) AND NOT EXISTS(SELECT 1 FROM remote_mime_parts rp WHERE rp.account=h.account AND rp.folder=h.folder AND rp.validity=h.validity AND rp.uid=h.uid AND rp.is_attachment=1)");
        }
    }
    if let Some(from) = f.date_from {
        sql.push_str(" AND l.date_utc>=?");
        values.push(Value::Integer(from));
    }
    if let Some(to) = f.date_to {
        sql.push_str(" AND l.date_utc<=?");
        values.push(Value::Integer(to));
    }
    if let Some(unread) = f.unread {
        sql.push_str(" AND l.unread=?");
        values.push(Value::Integer(if unread { 1 } else { 0 }));
    }
    if let Some(starred) = f.starred {
        sql.push_str(" AND coalesce(json_extract(h.payload,'$.starred'),0)=?");
        values.push(Value::Integer(if starred { 1 } else { 0 }));
    }
    if !f.labels.is_empty() {
        let mut unique: Vec<i64> = f.labels.clone();
        unique.sort_unstable();
        unique.dedup();
        let placeholders = vec!["?"; unique.len()].join(",");
        sql.push_str(&format!(
            " AND (SELECT count(DISTINCT ml2.label_id) FROM mail_labels ml2 WHERE ml2.mail_id=l.id AND ml2.label_id IN ({}))=?",
            placeholders
        ));
        for id in &unique {
            values.push(Value::Integer(*id));
        }
        values.push(Value::Integer(unique.len() as i64));
    }

    let mut cursor_sql = String::new();
    let mut cursor_values: Vec<Value> = Vec::new();
    if let Some(c) = cursor {
        cursor_sql = " WHERE (rank,starred,date_utc,account,folder,validity,uid) < (?,?,?,?,?,?,?)".to_string();
        cursor_values.push(Value::Integer(c.rank));
        cursor_values.push(Value::Integer(c.starred));
        cursor_values.push(Value::Integer(c.date_utc));
        cursor_values.push(Value::Text(c.account_key.clone()));
        cursor_values.push(Value::Text(c.folder.clone()));
        cursor_values.push(Value::Integer(c.validity as i64));
        cursor_values.push(Value::Integer(c.uid as i64));
    }

    let mut rank_sql = String::from("0");
    let mut rank_values: Vec<Value> = Vec::new();
    if !q_phrase.is_empty() && !q.is_empty() {
        let phrase = format!(" {} ", q_phrase);
        let subject = norm_sql("json_extract(inner_src.payload,'$.subject')");
        let sender = norm_sql("json_extract(inner_src.payload,'$.sender')");
        let address = norm_sql("json_extract(inner_src.payload,'$.address')");
        let mut parts: Vec<String> = Vec::new();
        parts.push(format!("CASE WHEN {subject}=? THEN 5000 ELSE 0 END"));
        rank_values.push(Value::Text(phrase.clone()));
        parts.push(format!("CASE WHEN instr({subject},?)>0 THEN 2000 ELSE 0 END"));
        rank_values.push(Value::Text(phrase.clone()));
        parts.push(format!("CASE WHEN instr({sender},?)>0 OR {address}=? THEN 1500 ELSE 0 END"));
        rank_values.push(Value::Text(phrase.clone()));
        rank_values.push(Value::Text(phrase.clone()));
        for key in ["$.to", "$.cc", "$.reply_to"] {
            parts.push(format!(
                "CASE WHEN EXISTS(SELECT 1 FROM json_each(coalesce(json_extract(inner_src.payload,'{}'),'[]')) r WHERE instr({},?)>0) THEN 1200 ELSE 0 END",
                key,
                norm_sql("r.value")
            ));
            rank_values.push(Value::Text(phrase.clone()));
        }
        parts.push(format!(
            "CASE WHEN EXISTS(SELECT 1 FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id WHERE ml.account=inner_src.account AND ml.folder=inner_src.folder AND ml.validity=inner_src.validity AND ml.uid=inner_src.uid AND instr({},?)>0) OR EXISTS(SELECT 1 FROM remote_mime_parts rp WHERE rp.account=inner_src.account AND rp.folder=inner_src.folder AND rp.validity=inner_src.validity AND rp.uid=inner_src.uid AND rp.is_attachment=1 AND instr({},?)>0) THEN 1000 ELSE 0 END",
            norm_sql("a.filename"),
            norm_sql("coalesce(rp.filename,'')")
        ));
        rank_values.push(Value::Text(phrase.clone()));
        rank_values.push(Value::Text(phrase.clone()));
        if let Some(body_phrase) = fts_phrase_query(q) {
            parts.push(format!(
                "CASE WHEN (inner_src.account,inner_src.folder,inner_src.validity,inner_src.uid) IN (SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?) THEN 800 ELSE 0 END"
            ));
            rank_values.push(Value::Text(body_phrase));
        }
        parts.push(format!("CASE WHEN {} THEN 900 ELSE 0 END", document_match_condition("inner_src", q_numeric)));
        for _ in 0..6 {
            rank_values.push(Value::Text(if q_numeric { q_phrase.clone() } else { q.to_string() }));
        }
        rank_sql = parts.join("+");
    }
    let final_sql = format!(
        "SELECT payload,account,folder,validity,uid,starred,date_utc,rank FROM (SELECT payload,account,folder,validity,uid,starred,date_utc,({}) AS rank FROM ({}) inner_src) ranked {} ORDER BY rank DESC,starred DESC,date_utc DESC,account DESC,folder DESC,validity DESC,uid DESC LIMIT ?",
        rank_sql, sql, cursor_sql
    );
    let mut final_values = rank_values;
    final_values.extend(values);
    final_values.extend(cursor_values);
    final_values.push(Value::Integer(size as i64 + 1));
    let mut stmt = db.prepare(&final_sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(final_values.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, u32>(3)?,
                r.get::<_, u32>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut sources = Vec::new();
    let mut last = None;
    let mut more = false;
    for row in rows {
        let (payload, account_key, folder, validity, uid, starred, date_utc, rank) =
            row.map_err(|e| e.to_string())?;
        if items.len() == size {
            more = true;
            break;
        }
        let mut header: Incoming = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
        header.preview.clear();
        if !q.is_empty() {
            sources.extend(document_sources_for_message(
                db, &account_key, &folder, validity, uid, &header.message_id, q, q_numeric,
            )?);
        }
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
            rank,
            starred,
            date_utc,
            account_key,
            folder,
            validity,
            uid,
        });
    }
    let unindexed_bodies: i64 = db
        .query_row(
            "SELECT count(*) FROM local_headers h WHERE h.account IN (SELECT value FROM json_each(?1)) AND NOT EXISTS(SELECT 1 FROM bodies b WHERE b.account=h.account AND b.folder=h.folder AND b.validity=h.validity AND b.uid=h.uid)",
            params![keys_json],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let (crm_organizations, crm_contacts) = if cursor.is_none() && !q.trim().is_empty() {
        crm_search_hits(db, q, 8)?
    } else { (Vec::new(), Vec::new()) };
    Ok(SearchPage {
        items,
        next_cursor: if more { last } else { None },
        unindexed_bodies,
        crm_organizations,
        crm_contacts,
        sources,
    })
}

#[derive(Serialize)]
pub(super) struct RecipientSuggestion {
    pub email: String,
    pub name: Option<String>,
    pub organization: Option<String>,
    pub frequency: i64,
    pub last_used: i64,
}

/// Recipient autocomplete reuses CRM `contacts`/`organizations` and existing message history.
pub(super) fn recipient_suggestions(
    db: &Connection,
    query: &str,
    limit: u32,
) -> Result<Vec<RecipientSuggestion>, String> {
    let q = query.trim().to_lowercase();
    let size = limit.clamp(1, 50) as i64;
    let extract = |expr: &str| {
        format!(
            "CASE WHEN instr({0},'<')>0 AND instr({0},'>')>instr({0},'<') THEN trim(substr({0},instr({0},'<')+1,instr({0},'>')-instr({0},'<')-1)) ELSE trim({0}) END",
            expr
        )
    };
    let addr = extract("coalesce(json_extract(payload,'$.address'),'')");
    let to = extract("coalesce(j.value,'')");
    let sql = format!("WITH history AS (
         SELECT barabachka_lower({addr}) email,
                coalesce(json_extract(payload,'$.sender'),'') name, date_utc last
         FROM headers WHERE instr(coalesce(json_extract(payload,'$.address'),''),'@')>0
         UNION ALL
         SELECT barabachka_lower({to}), '', date_utc
         FROM headers, json_each(coalesce(json_extract(payload,'$.to'),'[]')) j
         WHERE instr(coalesce(j.value,''),'@')>0
         UNION ALL
         SELECT barabachka_lower({to}), '', date_utc
         FROM headers, json_each(coalesce(json_extract(payload,'$.cc'),'[]')) j
         WHERE instr(coalesce(j.value,''),'@')>0
         UNION ALL
         SELECT barabachka_lower({to}), '', date_utc
         FROM headers, json_each(coalesce(json_extract(payload,'$.reply_to'),'[]')) j
         WHERE instr(coalesce(j.value,''),'@')>0
       ), agg AS (
         SELECT email, max(nullif(trim(name),'')) name, max(last) last_used, count(*) frequency
         FROM history WHERE email<>'' AND instr(email,'@')>0 GROUP BY email
       ), crm_raw AS (
         SELECT ce.normalized email, c.name name, o.name org
         FROM contacts c
         JOIN crm_contact_emails ce ON ce.contact_id=c.id
         LEFT JOIN organization_contacts oc ON oc.contact_id=c.id
         LEFT JOIN organizations o ON o.id=oc.organization_id AND o.archived_at IS NULL AND o.merged_into_id IS NULL
         WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL AND instr(ce.normalized,'@')>0
         UNION ALL
         SELECT oe.normalized, NULL, o.name
         FROM crm_organization_emails oe JOIN organizations o ON o.id=oe.organization_id
         WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL
         UNION ALL
         SELECT lower(trim(c.email)), c.name,
                (SELECT o.name FROM organization_contacts oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=c.id AND o.archived_at IS NULL AND o.merged_into_id IS NULL ORDER BY (o.name IS NULL),o.id LIMIT 1)
         FROM contacts c WHERE trim(coalesce(c.email,''))<>'' AND instr(c.email,'@')>0
       ), crm AS (
         SELECT email, max(nullif(trim(name),'')) name, max(org) org
         FROM crm_raw WHERE email<>'' GROUP BY email
       ), combined AS (
         SELECT cr.email, coalesce(nullif(trim(cr.name),''),a.name) name, cr.org organization,
                coalesce(a.frequency,0) frequency, coalesce(a.last_used,0) last_used, 1 in_crm
         FROM crm cr LEFT JOIN agg a ON a.email=cr.email
         UNION ALL
         SELECT a.email, a.name, NULL organization, a.frequency, a.last_used, 0 in_crm
         FROM agg a WHERE NOT EXISTS (SELECT 1 FROM crm cr WHERE cr.email=a.email)
       )
       SELECT email, name, organization, frequency, last_used
       FROM combined
       WHERE ?1='' OR instr(email,?1)>0
          OR instr(barabachka_lower(coalesce(name,'')),?1)>0
          OR instr(barabachka_lower(coalesce(organization,'')),?1)>0
       ORDER BY (frequency + CASE WHEN last_used > unixepoch()-2592000 THEN 10 ELSE 0 END) DESC,
                last_used DESC, frequency DESC, in_crm DESC, email ASC
       LIMIT ?2");
    let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![q, size], |r| {
            Ok(RecipientSuggestion {
                email: r.get(0)?,
                name: r.get(1)?,
                organization: r.get(2)?,
                frequency: r.get(3)?,
                last_used: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub(super) fn recipient_suggestions_cmd(
    query: String,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<RecipientSuggestion>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    recipient_suggestions(&db, &query, limit.unwrap_or(12))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCOUNT: &str = r#"["imap.example.test",993,"alex"]"#;

    fn memory() -> Connection {
        open_cache(std::path::Path::new(":memory:")).unwrap()
    }

    fn account() -> MailPageAccount {
        MailPageAccount {
            host: "imap.example.test".into(),
            port: 993,
            login: "alex".into(),
        }
    }

    fn seed(
        db: &Connection,
        uid: u32,
        folder: &str,
        local_folder: &str,
        subject: &str,
        sender: &str,
        address: &str,
        date_utc: i64,
        unread: bool,
        starred: bool,
        extra: serde_json::Value,
    ) -> i64 {
        let mut obj = serde_json::Map::new();
        obj.insert("account".into(), serde_json::json!(ACCOUNT));
        obj.insert("folder".into(), serde_json::json!(folder));
        obj.insert("validity".into(), serde_json::json!(5));
        obj.insert("uid".into(), serde_json::json!(uid));
        obj.insert("key".into(), serde_json::json!(format!("5:{uid}")));
        obj.insert("sender".into(), serde_json::json!(sender));
        obj.insert("address".into(), serde_json::json!(address));
        obj.insert("subject".into(), serde_json::json!(subject));
        obj.insert("date".into(), serde_json::json!(""));
        obj.insert(
            "message_id".into(),
            serde_json::json!(format!("<{uid}@example.test>")),
        );
        obj.insert("unread".into(), serde_json::json!(unread));
        obj.insert("starred".into(), serde_json::json!(starred));
        if let serde_json::Value::Object(extra) = extra {
            for (k, v) in extra {
                obj.insert(k, v);
            }
        }
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,?2,5,?3,?4,?5)",
            params![
                ACCOUNT,
                folder,
                uid,
                serde_json::Value::Object(obj).to_string(),
                date_utc
            ],
        )
        .unwrap();
        let id: i64 = db
            .query_row(
                "SELECT id FROM local_mail WHERE account=?1 AND folder=?2 AND validity=5 AND uid=?3",
                params![ACCOUNT, folder, uid],
                |r| r.get(0),
            )
            .unwrap();
        if local_folder != folder {
            db.execute(
                "UPDATE local_mail SET local_folder=?2 WHERE id=?1",
                params![id, local_folder],
            )
            .unwrap();
        }
        id
    }

    fn add_body(db: &Connection, folder: &str, uid: u32, text: &str) {
        let body = MailBody {
            text: text.to_string(),
            html: None,
        };
        db.execute(
            "INSERT OR REPLACE INTO bodies(account,folder,validity,uid,payload) VALUES(?1,?2,5,?3,?4)",
            params![
                ACCOUNT,
                folder,
                uid,
                serde_json::to_string(&body).unwrap()
            ],
        )
        .unwrap();
    }

    fn run(
        db: &Connection,
        q: &str,
        filters: Option<&SearchFilters>,
        cursor: Option<&UnifiedMailCursor>,
        limit: u32,
    ) -> SearchPage {
        search_cache_extended(db, &[account()], q, filters, cursor, limit).unwrap()
    }

    #[test]
    fn fts_match_list_preserves_folder_epoch_and_uid_identity(){
        let db=memory();
        let wanted=seed(&db,1,"INBOX","INBOX","Заявка","Иван","ivan@example.test",200,false,false,serde_json::json!({}));
        seed(&db,1,"Orders","Orders","Другое","Иван","ivan@example.test",300,false,false,serde_json::json!({}));
        seed(&db,2,"INBOX","INBOX","Другое","Иван","ivan@example.test",100,false,false,serde_json::json!({}));
        add_body(&db,"INBOX",1,"контроллер ТЭ-80");
        add_body(&db,"Orders",1,"прочее");
        assert_eq!(run(&db,"контроллер",None,None,50).items.iter().map(|i|i.header.local_id).collect::<Vec<_>>(),vec![wanted]);
        let filters=SearchFilters{body:"контроллер".into(),..Default::default()};
        assert_eq!(run(&db,"",Some(&filters),None,50).items[0].header.local_id,wanted);
        // FTS's unindexed columns store exact numeric epoch/UID values.
        let plan=db.prepare("EXPLAIN QUERY PLAN SELECT h.uid FROM headers h WHERE (h.account,h.folder,h.validity,h.uid) IN (SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?1)").unwrap().query_map(["контроллер"],|r|r.get::<_,String>(3)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
        assert!(!plan.iter().any(|line|line.contains("CORRELATED")),"{plan:?}");
    }

    #[test]
    fn search_supports_filters_cyrillic_pagination_and_unindexed_bodies() {
        let db = memory();
        let label1: i64 = {
            db.execute("INSERT INTO labels(name,color) VALUES('One','#111111')", [])
                .unwrap();
            db.last_insert_rowid()
        };
        let label2: i64 = {
            db.execute("INSERT INTO labels(name,color) VALUES('Two','#222222')", [])
                .unwrap();
            db.last_insert_rowid()
        };
        let a = seed(
            &db,
            1,
            "INBOX",
            "INBOX",
            "Счёт на оплату",
            "Иван Петров",
            "ivan@example.test",
            300,
            true,
            true,
            serde_json::json!({"to": ["alex@example.test"]}),
        );
        add_body(&db, "INBOX", 1, "Прошу оплатить счёт до пятницы");
        db.execute(
            "INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,encoded_size,is_attachment) VALUES(?1,'INBOX',5,1,'2','application/pdf','invoice.pdf',100,1)",
            [ACCOUNT],
        )
        .unwrap();
        for l in [label1, label2] {
            db.execute(
                "INSERT INTO mail_labels(mail_id,label_id) VALUES(?1,?2)",
                params![a, l],
            )
            .unwrap();
        }
        let b = seed(
            &db,
            2,
            "Orders",
            "Orders",
            "Годовой отчёт",
            "Мария",
            "maria@example.test",
            200,
            false,
            false,
            serde_json::json!({"to": ["alex@example.test"], "cc": ["boss@example.test"]}),
        );
        add_body(&db, "Orders", 2, "Отчёт готов к отправке");
        db.execute(
            "INSERT INTO mail_labels(mail_id,label_id) VALUES(?1,?2)",
            params![b, label1],
        )
        .unwrap();
        let c = seed(
            &db,
            3,
            "INBOX",
            "INBOX",
            "Без тела",
            "Billing",
            "billing@example.test",
            100,
            true,
            false,
            serde_json::json!({"to": ["alex@example.test"]}),
        );

        // FTS query works for Cyrillic subject/body.
        assert_eq!(run(&db, "счёт", None, None, 50).items.len(), 1);
        assert_eq!(run(&db, "счёт", None, None, 50).items[0].header.local_id, a);
        assert_eq!(run(&db, "отчёт", None, None, 50).items[0].header.local_id, b);
        assert_eq!(run(&db, "оплатить", None, None, 50).items[0].header.local_id, a);

        let filters = |f: SearchFilters| run(&db, "", Some(&f), None, 50);
        let ids = |page: &SearchPage| -> Vec<i64> {
            page.items
                .iter()
                .map(|i| i.header.local_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&filters(SearchFilters { subject: "оплат".into(), ..Default::default() })), vec![a]);
        assert_eq!(ids(&filters(SearchFilters { sender: "петров".into(), ..Default::default() })), vec![a]);
        assert_eq!(ids(&filters(SearchFilters { recipient: "boss@".into(), ..Default::default() })), vec![b]);
        assert_eq!(ids(&filters(SearchFilters { body: "отчёт".into(), ..Default::default() })), vec![b]);
        assert_eq!(ids(&filters(SearchFilters { attachment_name: "invoice".into(), ..Default::default() })), vec![a]);
        assert_eq!(ids(&filters(SearchFilters { attachment_type: "pdf".into(), ..Default::default() })), vec![a]);
        assert_eq!(ids(&filters(SearchFilters { has_attachment: Some(true), ..Default::default() })), vec![a]);
        assert_eq!(ids(&filters(SearchFilters { has_attachment: Some(false), ..Default::default() })), vec![b, c]);
        assert_eq!(ids(&filters(SearchFilters {
            date_from: Some(150),
            date_to: Some(250),
            ..Default::default()
        })), vec![b]);
        assert_eq!(ids(&filters(SearchFilters { account: Some(ACCOUNT.into()), ..Default::default() })).len(), 3);
        assert_eq!(ids(&filters(SearchFilters { folder: "Orders".into(), ..Default::default() })), vec![b]);
        assert_eq!(ids(&filters(SearchFilters { labels: vec![label1], ..Default::default() })), vec![a, b]);
        assert_eq!(ids(&filters(SearchFilters { labels: vec![label1, label2], ..Default::default() })), vec![a]);
        assert_eq!(ids(&filters(SearchFilters { unread: Some(true), ..Default::default() })), vec![a, c]);
        assert_eq!(ids(&filters(SearchFilters { starred: Some(true), ..Default::default() })), vec![a]);
        assert_eq!(
            ids(&filters(SearchFilters { subject: "' OR 1=1 --".into(), ..Default::default() })),
            Vec::<i64>::new()
        );
        let page = run(
            &db,
            "счёт",
            Some(&SearchFilters { folder: "Orders".into(), ..Default::default() }),
            None,
            50,
        );
        assert!(page.items.is_empty());
        assert_eq!(page.unindexed_bodies, 1);

        // Cursor pagination returns every row once.
        let f = SearchFilters { account: Some(ACCOUNT.into()), ..Default::default() };
        let first = run(&db, "", Some(&f), None, 2);
        assert_eq!(first.items.len(), 2);
        assert!(first.next_cursor.is_some());
        assert_eq!(first.unindexed_bodies, 1);
        let second = run(&db, "", Some(&f), first.next_cursor.as_ref(), 2);
        assert_eq!(second.items.len(), 1);
        assert!(second.next_cursor.is_none());
        let mut all = first
            .items
            .iter()
            .chain(second.items.iter())
            .map(|i| i.header.local_id)
            .collect::<Vec<_>>();
        all.sort_unstable();
        assert_eq!(all, vec![a, b, c]);
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn recipient_suggestions_combine_crm_and_history_without_duplicates() {
        let db = memory();
        db.execute(
            "INSERT INTO organizations(id,inn,name) VALUES(1,'7700000000','ООО Ромашка')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO contacts(id,email,name) VALUES(1,'Client@Example.test','Клиент')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO organization_contacts(organization_id,contact_id) VALUES(1,1)",
            [],
        )
        .unwrap();
        let insert_history = |uid: u32, date: i64, to: serde_json::Value, cc: serde_json::Value, reply: serde_json::Value| {
            let payload = serde_json::json!({
                "address": if uid == 1 { "ivan@example.test" } else { "oleg@example.test" },
                "sender": if uid == 1 { "Иван" } else { "Олег" },
                "to": to,
                "cc": cc,
                "reply_to": reply
            })
            .to_string();
            db.execute(
                "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',5,?2,?3,?4)",
                params![ACCOUNT, uid, payload, date],
            )
            .unwrap();
        };
        insert_history(
            1,
            100,
            serde_json::json!(["Name <Oleg@Example.test>"]),
            serde_json::json!(["client@example.test"]),
            serde_json::json!(["Reply@Example.test"]),
        );
        for uid in 2..=4 {
            insert_history(uid, 50, serde_json::json!(["oleg@example.test"]), serde_json::json!([]), serde_json::json!([]));
        }
        let all = recipient_suggestions(&db, "", 20).unwrap();
        let emails: Vec<&str> = all.iter().map(|s| s.email.as_str()).collect();
        assert_eq!(emails.len(), 4);
        let mut unique = emails.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 4);
        let oleg = all.iter().find(|s| s.email == "oleg@example.test").unwrap();
        assert_eq!(oleg.frequency, 7);
        assert_eq!(all[0].email, "oleg@example.test");
        let client = all.iter().find(|s| s.email == "client@example.test").unwrap();
        assert_eq!(client.name.as_deref(), Some("Клиент"));
        assert_eq!(client.organization.as_deref(), Some("ООО Ромашка"));
        assert_eq!(client.frequency, 1);
        let by_org = recipient_suggestions(&db, "ромаш", 20).unwrap();
        assert_eq!(by_org.len(), 1);
        assert_eq!(by_org[0].email, "client@example.test");
        assert_eq!(
            recipient_suggestions(&db, "олег", 20)
                .unwrap()
                .into_iter()
                .map(|s| s.email)
                .collect::<Vec<_>>(),
            vec!["oleg@example.test"]
        );
        assert_eq!(
            recipient_suggestions(&db, "иван", 20)
                .unwrap()
                .into_iter()
                .map(|s| s.email)
                .collect::<Vec<_>>(),
            vec!["ivan@example.test"]
        );
        assert_eq!(recipient_suggestions(&db, "client", 1).unwrap().len(), 1);
        assert!(recipient_suggestions(&db, "%' OR 1=1 --", 20)
            .unwrap()
            .is_empty());
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn unified_search_matches_invoice_variants_ranks_exact_and_never_merges_suffixes() {
        let db = memory();
        let exact = seed(
            &db, 1, "INBOX", "INBOX", "УТ-11036", "Иван", "ivan@example.test", 300, false, false,
            serde_json::json!({"to": ["Бухгалтерия <boss@example.test>"]}),
        );
        let spaced = seed(
            &db, 2, "INBOX", "INBOX", "Счёт УТ 11036 на оплату", "Мария", "maria@example.test", 200, false, false,
            serde_json::json!({"to": ["alex@example.test"]}),
        );
        let bare = seed(
            &db, 3, "INBOX", "INBOX", "Оплата счёта 11036", "Пётр", "petr@example.test", 100, false, false,
            serde_json::json!({"to": ["alex@example.test"]}),
        );
        let other_invoice = seed(
            &db, 4, "INBOX", "INBOX", "УТ-211036", "Олег", "oleg@example.test", 400, false, false,
            serde_json::json!({"to": ["alex@example.test"]}),
        );
        db.execute(
            "INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,encoded_size,is_attachment) VALUES(?1,'INBOX',5,4,'2','application/pdf','211036.pdf',100,1)",
            [ACCOUNT],
        )
        .unwrap();
        let suffix = seed(
            &db, 5, "INBOX", "INBOX", "Счёт 110360", "Анна", "anna@example.test", 500, false, false,
            serde_json::json!({"to": ["alex@example.test"]}),
        );
        db.execute(
            "INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,encoded_size,is_attachment) VALUES(?1,'INBOX',5,5,'2','application/pdf','110360.pdf',100,1)",
            [ACCOUNT],
        )
        .unwrap();
        let ids = |page: &SearchPage| page.items.iter().map(|i| i.header.local_id).collect::<Vec<_>>();

        // All invoice spelling variants are found by the digits, exact numbering first.
        let found = run(&db, "11036", None, None, 50);
        assert_eq!(found.items[0].header.local_id, exact);
        assert!(ids(&found).contains(&spaced));
        assert!(ids(&found).contains(&bare));
        assert!(!ids(&found).contains(&other_invoice));
        assert!(!ids(&found).contains(&suffix));
        assert!(ids(&run(&db, "211036", None, None, 50)).contains(&other_invoice));
        assert_eq!(ids(&run(&db, "110360", None, None, 50)), vec![suffix]);

        // Hyphen and space variants match each other; exact subject is ranked first.
        let dotted = run(&db, "УТ-11036", None, None, 50);
        assert_eq!(dotted.items[0].header.local_id, exact);
        assert!(ids(&dotted).contains(&spaced));
        let spaced_query = run(&db, "УТ 11036", None, None, 50);
        assert_eq!(spaced_query.items[0].header.local_id, exact);
        assert!(ids(&spaced_query).contains(&spaced));

        // Unified search includes recipients by name or address.
        assert!(ids(&run(&db, "boss@example.test", None, None, 50)).contains(&exact));
        assert!(ids(&run(&db, "Бухгалтерия", None, None, 50)).contains(&exact));

        // Pagination preserves ranking across pages.
        let page1 = run(&db, "11036", None, None, 1);
        assert_eq!(page1.items.len(), 1);
        let cursor = page1.next_cursor.as_ref().unwrap();
        let page2 = run(&db, "11036", None, Some(cursor), 10);
        assert!(!ids(&page2).contains(&page1.items[0].header.local_id));
        assert!(!ids(&page2).contains(&other_invoice));
    }
    #[test]
    fn crm_search_hits_and_autocomplete_filter_archived_and_respect_pagination() {
        let mut db = memory();
        let org = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ромашка".into()), short_name: Some("Ромашка".into()),
            kpp: Some("773601001".into()), ogrn: Some("1027700132195".into()), region: Some("Москва".into()),
            city: Some("Москва".into()), phones: Some(vec!["+7 (495) 111-22-33".into()]),
            emails: Some(vec!["sales@romashka.ru".into()]), domains: Some(vec!["romashka.ru".into()]), ..Default::default()
        }).unwrap();
        let contact = crate::crm::entities::save_contact(&mut db, None, crate::crm::entities::ContactInput {
            emails: Some(vec!["client@romashka.ru".into()]), phones: Some(vec!["+7 (495) 222-33-44".into()]),
            first_name: Some("Иван".into()), last_name: Some("Петров".into()), position: Some("Директор".into()),
            organization_ids: Some(vec![org.id]), ..Default::default()
        }).unwrap();
        let archived = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7736050003".into(), name: Some("ООО Ромашка Архив".into()), ..Default::default()
        }).unwrap();
        db.execute("UPDATE organizations SET archived_at=unixepoch() WHERE id=?1", [archived.id]).unwrap();
        let merged = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7707083815".into(), name: Some("ООО Ромашка Слияние".into()), ..Default::default()
        }).unwrap();
        db.execute("UPDATE organizations SET merged_into_id=?2,archived_at=unixepoch() WHERE id=?1", params![merged.id, org.id]).unwrap();

        let by_name = run(&db, "ромаш", None, None, 20);
        assert_eq!(by_name.crm_organizations.len(), 1);
        assert_eq!(by_name.crm_organizations[0].id, org.id);
        assert!(by_name.crm_contacts.iter().any(|c| c.id == contact.id));
        assert_eq!(by_name.crm_contacts[0].organization.as_deref(), Some("ООО Ромашка"));

        let by_inn = run(&db, "7707083893", None, None, 20);
        assert_eq!(by_inn.crm_organizations[0].id, org.id);
        let by_phone = run(&db, "+7 (495) 111-22-33", None, None, 20);
        assert!(by_phone.crm_organizations.iter().any(|o| o.id == org.id));
        let by_contact_phone = run(&db, "222-33-44", None, None, 20);
        assert!(by_contact_phone.crm_contacts.iter().any(|c| c.id == contact.id));
        let by_email = run(&db, "client@romashka.ru", None, None, 20);
        assert!(by_email.crm_contacts.iter().any(|c| c.id == contact.id));
        let by_domain = run(&db, "romashka.ru", None, None, 20);
        assert!(by_domain.crm_organizations.iter().any(|o| o.id == org.id));
        let none = run(&db, "zzz-no-match", None, None, 20);
        assert!(none.crm_organizations.is_empty());
        assert!(none.crm_contacts.is_empty());

        // CRM hits are only attached to the first page.
        seed(&db, 1, "INBOX", "INBOX", "Письмо от Ромашки", "Иван", "client@romashka.ru", 100, false, false, serde_json::json!({}));
        seed(&db, 2, "INBOX", "INBOX", "Второе письмо Ромашки", "Иван", "client@romashka.ru", 90, false, false, serde_json::json!({}));
        let first = run(&db, "ромаш", None, None, 1);
        assert!(!first.crm_organizations.is_empty());
        let cursor = first.next_cursor.as_ref().unwrap();
        let next = run(&db, "ромаш", None, Some(cursor), 20);
        assert!(next.crm_organizations.is_empty());
        assert!(next.crm_contacts.is_empty());

        let suggestions = recipient_suggestions(&db, "ромаш", 20).unwrap();
        assert!(suggestions.iter().any(|s| s.email == "client@romashka.ru" && s.organization.as_deref() == Some("ООО Ромашка")));
        let by_contact_name = recipient_suggestions(&db, "петров", 20).unwrap();
        assert!(by_contact_name.iter().any(|s| s.email == "client@romashka.ru"));
        let _ = merged;
    }


    #[test]
    fn unified_search_finds_extracted_documents_invoices_and_exact_sources() {
        let db = memory();
        let a = seed(&db, 1, "INBOX", "INBOX", "Письмо без номера", "Иван", "ivan@example.test", 300, false, false, serde_json::json!({}));
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m-doc',?1,x'00')", [ACCOUNT]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',5,1,'m-doc')", [ACCOUNT]).unwrap();
        db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m-doc','1','scan.pdf','application/pdf',x'00')", []).unwrap();
        let attachment: i64 = db.query_row("SELECT id FROM attachments WHERE message_id='m-doc'", [], |r| r.get(0)).unwrap();
        let document: i64 = db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment], |r| r.get(0)).unwrap();
        db.execute("INSERT INTO document_extractions(document_id,extractor,version,status) VALUES(?1,'pdf','7','completed')", [document]).unwrap();
        let extraction: i64 = db.query_row("SELECT id FROM document_extractions WHERE document_id=?1", [document], |r| r.get(0)).unwrap();
        db.execute(
            "INSERT INTO document_blocks(extraction_id,ordinal,kind,text,locator_json) VALUES(?1,1,'page','Счёт на оплату № УТ-4471 ИНН 7707083893','{\"page\":1}')",
            [extraction],
        ).unwrap();
        db.execute("INSERT INTO document_tables(extraction_id,ordinal,title,locator_json) VALUES(?1,1,'Лист1','{\"sheet\":\"Лист1\"}')", [extraction]).unwrap();
        let table: i64 = db.query_row("SELECT id FROM document_tables WHERE extraction_id=?1", [extraction], |r| r.get(0)).unwrap();
        db.execute("INSERT INTO document_cells(table_id,row_index,column_index,raw_text) VALUES(?1,2,3,'Артикул 7788')", [table]).unwrap();
        db.execute_batch("INSERT INTO organizations(id,inn,name) VALUES(1,'0000000000','Внутренний'),(2,'500100732259','Покупатель'); INSERT INTO own_organizations(organization_id) VALUES(1); INSERT INTO invoices(id,supplier_id,number) VALUES(1,1,'УТ-9001'); INSERT INTO invoice_revisions(id,invoice_id,buyer_id,buyer_kpp,invoice_date,content_fingerprint,currency,total_minor) VALUES(1,1,2,'500101001','2026-01-02','fp','RUB',1000);").unwrap();
        db.execute("INSERT INTO invoice_sources(revision_id,message_id,attachment_id) VALUES(1,'m-doc',?1)", [attachment]).unwrap();

        let ids = |page: &SearchPage| page.items.iter().map(|i| i.header.local_id).collect::<Vec<_>>();
        // Text inside an extracted PDF is searchable even without it in subject or filename.
        let block = run(&db, "4471", None, None, 20);
        assert_eq!(ids(&block), vec![a]);
        assert!(block.sources.iter().any(|s| s.kind == "page" && s.filename == "scan.pdf" && s.locator == serde_json::json!({"page":1}) && s.excerpt.contains("4471")));
        // Numeric token boundaries are preserved for document numbers too.
        assert!(run(&db, "11036", None, None, 20).items.is_empty());
        // Spreadsheet cells retain exact sheet/row/column provenance.
        let cell = run(&db, "7788", None, None, 20);
        assert_eq!(ids(&cell), vec![a]);
        let source = cell.sources.iter().find(|s| s.kind == "cell").expect("cell source");
        assert_eq!(source.locator["row"], 2);
        assert_eq!(source.locator["column"], 3);
        assert_eq!(source.locator["table"]["sheet"], "Лист1");
        // Structured invoice number and buyer INN are searchable with invoice source.
        let invoice_hit = run(&db, "9001", None, None, 20);
        assert_eq!(ids(&invoice_hit), vec![a]);
        assert!(invoice_hit.sources.iter().any(|s| s.kind == "invoice" && s.locator["invoice_number"] == "УТ-9001"));
        let by_inn_hit = run(&db, "500100732259", None, None, 20);
        assert_eq!(ids(&by_inn_hit), vec![a]);
        assert!(by_inn_hit.sources.iter().any(|s| s.kind == "invoice" && s.locator["buyer_inn"] == "500100732259"));
        assert!(run(&db, "неттакого", None, None, 20).items.is_empty());
        // OCR page text is searchable with page/confidence provenance; rejected pages are excluded.
        db.execute("INSERT INTO ocr_runs(document_id,image_hash,engine,version,language,status) VALUES(?1,'hash-1','tesseract','1','rus+eng','completed')", [document]).unwrap();
        let run_id: i64 = db.query_row("SELECT id FROM ocr_runs WHERE document_id=?1", [document], |r| r.get(0)).unwrap();
        db.execute("INSERT INTO ocr_pages(run_id,page_number,rotation,confidence,status,text) VALUES(?1,1,90,91.5,'auto','Скан документа 998877')", [run_id]).unwrap();
        let ocr_hit = run(&db, "998877", None, None, 20);
        assert_eq!(ids(&ocr_hit), vec![a]);
        let ocr_source = ocr_hit.sources.iter().find(|s| s.kind == "ocr").expect("ocr source");
        assert_eq!(ocr_source.locator["page"], 1);
        assert_eq!(ocr_source.locator["rotation"], 90);
        let page_id: i64 = db.query_row("SELECT id FROM ocr_pages WHERE run_id=?1", [run_id], |r| r.get(0)).unwrap();
        crate::ocr::review_page(&db, page_id, None, "rejected").unwrap();
        assert!(run(&db, "998877", None, None, 20).items.is_empty());
        crate::ocr::review_page(&db, page_id, Some("Проверенный текст 998877"), "verified").unwrap();
        assert_eq!(ids(&run(&db, "998877", None, None, 20)), vec![a]);

        // Extractors that are not completed must not leak unverified text.
        db.execute("UPDATE document_extractions SET status='failed' WHERE id=?1", [extraction]).unwrap();
        assert!(run(&db, "4471", None, None, 20).items.is_empty());
        db.execute("UPDATE document_extractions SET status='completed' WHERE id=?1", [extraction]).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0)).unwrap(),
            0
        );
    }

}
