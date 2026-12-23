//! Canonical read-model of commercial facts over existing CRM/document tables.
//! No parallel catalog/CRM is created; facts are computed from invoices,
//! invoice_revisions/items/sources and sales_requests/items/evidence/revisions.
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if version >= 27 { return Ok(db); }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        let has_column: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('invoice_revisions') WHERE name='supplier_inn')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if !has_column {
            db.execute_batch(include_str!("../migrations/0027_commercial_identity.sql")).map_err(|e| e.to_string())?;
        }
        db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(27)", []).map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=27;").map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => { db.execute_batch("COMMIT;").map_err(|e| e.to_string())?; Ok(db) }
        Err(error) => { let _ = db.execute_batch("ROLLBACK;"); Err(error) }
    }
}

fn account_login(account_key: &str) -> Option<String> {
    serde_json::from_str::<Value>(account_key).ok().and_then(|v| v.get(2).and_then(|x| x.as_str()).map(str::to_string))
}

fn direction_for_message(account_key: &str, raw: &[u8]) -> &'static str {
    let Some(login) = account_login(account_key) else { return "unknown"; };
    let Ok(mail) = mailparse::parse_mail(raw) else { return "unknown"; };
    use mailparse::MailHeaderMap;
    let from = mail.headers.get_first_value("From").unwrap_or_default();
    let senders = crate::parse_participant_addresses(&from);
    if senders.is_empty() { return "unknown"; }
    if senders.iter().any(|sender| sender.eq_ignore_ascii_case(&login)) { "outgoing_confirmed" } else { "incoming" }
}

#[derive(Clone)]
struct InvoiceRevisionRow {
    invoice_id: i64,
    number: String,
    supplier_id: i64,
    supplier_name: Option<String>,
    supplier_inn: Option<String>,
    revision_id: i64,
    buyer_id: i64,
    buyer_inn: String,
    buyer_name: Option<String>,
    buyer_kpp: Option<String>,
    supplier_kpp: Option<String>,
    invoice_date: String,
    currency: String,
    total_minor: i64,
    vat_minor: Option<i64>,
    fingerprint: String,
    source_message_id: Option<String>,
    source_account: Option<String>,
    source_raw: Option<Vec<u8>>,
    attachment_id: Option<i64>,
}

fn load_invoice_rows(db: &Connection) -> Result<Vec<InvoiceRevisionRow>, String> {
    let mut stmt = db.prepare(
        "SELECT i.id,i.number,i.supplier_id,o.name,o.inn,r.id,r.buyer_id,b.inn,b.name,r.buyer_kpp,r.supplier_kpp,
                r.invoice_date,r.currency,r.total_minor,r.vat_minor,r.content_fingerprint,r.supplier_inn,
                s.message_id,m.account,m.raw,s.attachment_id
         FROM invoices i
         JOIN invoice_revisions r ON r.invoice_id=i.id
         JOIN organizations o ON o.id=i.supplier_id
         JOIN organizations b ON b.id=r.buyer_id
         LEFT JOIN invoice_sources s ON s.revision_id=r.id
         LEFT JOIN mail_messages m ON m.id=s.message_id
         ORDER BY i.id,r.id,s.id",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok(InvoiceRevisionRow {
        invoice_id: r.get(0)?, number: r.get(1)?, supplier_id: r.get(2)?, supplier_name: r.get(3)?, supplier_inn: r.get(16)?,
        revision_id: r.get(5)?, buyer_id: r.get(6)?, buyer_inn: r.get(7)?, buyer_name: r.get(8)?,
        buyer_kpp: r.get(9)?, supplier_kpp: r.get(10)?, invoice_date: r.get(11)?, currency: r.get(12)?,
        total_minor: r.get(13)?, vat_minor: r.get(14)?, fingerprint: r.get(15)?,
        source_message_id: r.get(17)?, source_account: r.get(18)?, source_raw: r.get(19)?, attachment_id: r.get(20)?,
    })).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn invoice_items(db: &Connection, revision_id: i64) -> Result<Vec<Value>, String> {
    let mut stmt = db.prepare("SELECT ordinal,code,name,quantity,unit,unit_price,total_minor,vat_rate,vat_minor FROM invoice_items WHERE revision_id=?1 ORDER BY ordinal LIMIT 500").map_err(|e| e.to_string())?;
    let rows = stmt.query_map([revision_id], |r| Ok(json!({
        "ordinal": r.get::<_,i64>(0)?, "code": r.get::<_,Option<String>>(1)?, "name": r.get::<_,String>(2)?,
        "quantity": r.get::<_,String>(3)?, "unit": r.get::<_,Option<String>>(4)?, "unitPrice": r.get::<_,Option<String>>(5)?,
        "totalMinor": r.get::<_,i64>(6)?, "vatRate": r.get::<_,Option<String>>(7)?, "vatMinor": r.get::<_,Option<i64>>(8)?,
    }))).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// Build canonical invoice facts. Versions and duplicate attachments are never summed.
pub(super) fn canonical_invoices(db: &Connection) -> Result<(Vec<Value>, Vec<Value>), String> {
    let rows = load_invoice_rows(db)?;
    #[derive(Default)]
    struct Group {
        invoice_id: i64, number: String, supplier_id: i64, supplier_name: Option<String>, supplier_inn: Option<String>,
        buyer_id: i64, buyer_inn: String, buyer_name: Option<String>, buyer_kpp: Option<String>, supplier_kpp: Option<String>,
        invoice_date: String, currency: String,
        revisions: BTreeMap<i64, (String, i64, Option<i64>, String)>, // id -> date,total,vat,fingerprint
        source_messages: BTreeSet<String>, accounts: BTreeSet<String>, attachments: BTreeSet<i64>,
        directions: BTreeSet<String>, source_rows: usize,
    }
    let mut groups: BTreeMap<(String, i64, String, i64, String, String), Group> = BTreeMap::new();
    for row in rows {
        let account = row.source_account.clone().unwrap_or_default();
        let year = row.invoice_date.chars().take(4).collect::<String>();
        let key = (account.clone(), row.supplier_id, row.number.clone(), row.buyer_id, year, row.currency.clone());
        let group = groups.entry(key).or_insert_with(|| Group {
            invoice_id: row.invoice_id, number: row.number.clone(), supplier_id: row.supplier_id,
            supplier_name: row.supplier_name.clone(), supplier_inn: row.supplier_inn.clone(),
            buyer_id: row.buyer_id, buyer_inn: row.buyer_inn.clone(), buyer_name: row.buyer_name.clone(),
            buyer_kpp: row.buyer_kpp.clone(), supplier_kpp: row.supplier_kpp.clone(),
            invoice_date: row.invoice_date.clone(), currency: row.currency.clone(),
            ..Default::default()
        });
        group.revisions.entry(row.revision_id).or_insert((row.invoice_date.clone(), row.total_minor, row.vat_minor, row.fingerprint.clone()));
        if row.invoice_date > group.invoice_date { group.invoice_date = row.invoice_date.clone(); }
        if !account.is_empty() { group.accounts.insert(account.clone()); }
        if let Some(message) = row.source_message_id {
            group.source_messages.insert(message);
            if let (Some(acc), Some(raw)) = (row.source_account.as_deref(), row.source_raw.as_deref()) {
                group.directions.insert(direction_for_message(acc, raw).to_string());
            } else { group.directions.insert("unknown".to_string()); }
        }
        if let Some(attachment_id) = row.attachment_id { group.attachments.insert(attachment_id); }
        group.source_rows += 1;
    }
    // Number collision is scoped per account and per invoice year so yearly
    // numbering resets are not treated as duplicates, while cross-account data stays isolated.
    let mut collisions: BTreeMap<(String, String, String), BTreeSet<(i64, i64)>> = BTreeMap::new();
    for ((_account, _supplier, number, _buyer, year, _currency), group) in &groups {
        let identity = (group.supplier_id, group.buyer_id);
        for acc in &group.accounts {
            let key = (acc.clone(), number.clone(), year.clone());
            let set = collisions.entry(key).or_default();
            set.insert(identity);
        }
    }
    let mut facts = Vec::new();
    let mut review = Vec::new();
    for group in groups.values() {
        let latest_rev_id = group.revisions.keys().max().copied().unwrap_or(0);
        let (latest_date, latest_total, latest_vat, _latest_fp) = group.revisions.get(&latest_rev_id).cloned().unwrap_or_default();
        let source_account = group.accounts.iter().next().cloned().unwrap_or_default();
        let group_year: String = group.invoice_date.chars().take(4).collect();
        let collision_key = (source_account.clone(), group.number.clone(), group_year.clone());
        let collision = collisions.get(&collision_key).map(|set| set.len() > 1).unwrap_or(false);
        let mut reasons: Vec<String> = Vec::new();
        let direction = if group.directions.is_empty() { "unknown".to_string() }
            else if group.directions.iter().all(|d| d == "outgoing_confirmed") { "outgoing_confirmed".to_string() }
            else if group.directions.iter().all(|d| d == "incoming") { "incoming".to_string() }
            else if group.directions.contains("incoming") { "incoming".to_string() }
            else { "unknown".to_string() };
        if direction != "outgoing_confirmed" { reasons.push(format!("direction_{direction}")); }
        if group.currency.trim().is_empty() || group.currency == "UNKNOWN" { reasons.push("missing_currency".into()); }
        if latest_total < 0 { reasons.push("negative_total".into()); }
        if group.invoice_date.len() < 10 { reasons.push("missing_date".into()); }
        if group.buyer_inn.trim().is_empty() { reasons.push("missing_buyer".into()); }
        if group.buyer_inn == group.supplier_inn.as_deref().unwrap_or("") { reasons.push("buyer_supplier_ambiguous".into()); }
        if group.source_messages.is_empty() { reasons.push("missing_source".into()); }
        if collision { reasons.push("invoice_number_collision".into()); }
        let included = reasons.is_empty();
        let items = if latest_rev_id > 0 { invoice_items(db, latest_rev_id)? } else { Vec::new() };
        if included && items.is_empty() { reasons.push("missing_items".into()); }
        let included = included && !items.is_empty();
        let fact = json!({
            "type": "invoice",
            "documentType": "payment_invoice",
            "origin": "invoice_parser",
            "included": included,
            "exclusionReasons": reasons,
            "requiresReview": !included || collision,
            "invoiceId": group.invoice_id,
            "number": group.number,
            "invoiceDate": latest_date,
            "year": group.invoice_date.chars().take(4).collect::<String>(),
            "currency": if group.currency.is_empty() { "UNKNOWN" } else { &group.currency },
            "totalMinor": latest_total,
            "vatMinor": latest_vat,
            "amountUnit": "integer_minor_units",
            "direction": direction,
            "isRevenue": false,
            "supplier": {
                "id": group.supplier_id, "name": group.supplier_name, "inn": group.supplier_inn,
                "kpp": group.supplier_kpp, "namespace": "internal_supplier_namespace",
            },
            "buyer": {"id": group.buyer_id, "inn": group.buyer_inn, "name": group.buyer_name, "kpp": group.buyer_kpp},
            "accountKey": source_account,
            "revisionCount": group.revisions.len(),
            "versions": group.revisions.iter().map(|(id,(date,total,vat,_fp))| json!({"revisionId":id,"invoiceDate":date,"totalMinor":total,"vatMinor":vat})).collect::<Vec<_>>(),
            "latestRevisionId": latest_rev_id,
            "sourceMessages": group.source_messages,
            "attachments": group.attachments,
            "documents": group.source_rows,
            "numberCollision": collision,
            "items": items,
        });
        if !included || collision {
            review.push(json!({
                "kind": if collision { "invoice_number_collision" } else { "invoice_incomplete_or_unconfirmed" },
                "reference": format!("invoice:{}:{}", group.invoice_id, group.number),
                "reasons": reasons,
                "number": group.number, "buyerInn": group.buyer_inn, "accountKey": source_account,
            }));
        }
        facts.push(fact);
    }
    Ok((facts, review))
}

fn classification_kind(db: &Connection, document_id: Option<i64>, kind: &str) -> Result<String, String> {
    if kind == "invoice" {
        if let Some(document_id) = document_id {
            let text: Option<String> = db.query_row(
                "SELECT group_concat(coalesce(b.text,''),' ') FROM document_extractions e LEFT JOIN document_blocks b ON b.extraction_id=e.id WHERE e.document_id=?1 AND e.status='completed'",
                [document_id], |r| r.get(0),
            ).optional().map_err(|e| e.to_string())?.flatten();
            if let Some(text) = text {
                let lower = text.to_lowercase();
                if lower.contains("счет-фактура") || lower.contains("счёт-фактура") || lower.contains("упд") || lower.contains("универсальный передаточный") {
                    return Ok("invoice_factura_upd".into());
                }
            }
        }
        return Ok("payment_invoice".into());
    }
    Ok(kind.to_string())
}

/// Canonical sales/commercial document facts from existing document_intel/sales_* tables.
pub(super) fn canonical_sales(db: &Connection) -> Result<(Vec<Value>, Vec<Value>), String> {
    let mut stmt = db.prepare(
        "SELECT r.id,r.document_id,r.status,r.customer_name,r.external_number,r.requested_delivery_date,r.comment,
                c.kind,c.confidence,c.status,c.fields_json,c.extraction_id,
                (SELECT count(*) FROM sales_manual_edits m WHERE m.document_id=r.document_id),
                (SELECT count(*) FROM sales_request_sources s WHERE s.request_id=r.id),
                (SELECT group_concat(DISTINCT l.account) FROM sales_request_sources s JOIN mail_locations l ON l.message_id=s.message_id WHERE s.request_id=r.id),
                (SELECT group_concat(DISTINCT m.raw) FROM sales_request_sources s JOIN mail_messages m ON m.id=s.message_id WHERE s.request_id=r.id)
         FROM sales_requests r LEFT JOIN document_classifications c ON c.document_id=r.document_id ORDER BY r.id",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((
        r.get::<_,i64>(0)?, r.get::<_,Option<i64>>(1)?, r.get::<_,String>(2)?, r.get::<_,Option<String>>(3)?, r.get::<_,Option<String>>(4)?,
        r.get::<_,Option<String>>(5)?, r.get::<_,Option<String>>(6)?, r.get::<_,Option<String>>(7)?, r.get::<_,Option<f64>>(8)?,
        r.get::<_,Option<String>>(9)?, r.get::<_,Option<String>>(10)?, r.get::<_,Option<i64>>(11)?, r.get::<_,i64>(12)?, r.get::<_,i64>(13)?,
        r.get::<_,Option<String>>(14)?, r.get::<_,Option<String>>(15)?,
    ))).map_err(|e| e.to_string())?;
    let mut facts = Vec::new();
    let mut review = Vec::new();
    for row in rows {
        let (request_id, document_id, req_status, customer, number, delivery, comment, kind, confidence, class_status, fields_json, _extraction, manual_edits, source_count, accounts_joined, raws_joined) = row.map_err(|e| e.to_string())?;
        let kind = kind.unwrap_or_else(|| "unknown".into());
        let doc_type = classification_kind(db, document_id, &kind)?;
        let fields: Vec<Value> = fields_json.as_deref().and_then(|raw| serde_json::from_str::<Vec<Value>>(raw).ok()).unwrap_or_default();
        let manual = manual_edits > 0 || fields.iter().any(|f| f.get("manual").and_then(|v| v.as_bool()).unwrap_or(false));
        let mut directions: BTreeSet<String> = BTreeSet::new();
        if let (Some(accounts), Some(raws)) = (accounts_joined.as_deref(), raws_joined.as_deref()) {
            // group_concat may include commas in JSON; use source rows directly for accuracy.
            let _ = (accounts, raws);
            let mut src_stmt = db.prepare("SELECT l.account,m.raw FROM sales_request_sources s JOIN mail_locations l ON l.message_id=s.message_id JOIN mail_messages m ON m.id=s.message_id WHERE s.request_id=?1").map_err(|e| e.to_string())?;
            let src_rows = src_stmt.query_map([request_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,Vec<u8>>(1)?))).map_err(|e| e.to_string())?;
            for src in src_rows {
                let (account, raw) = src.map_err(|e| e.to_string())?;
                directions.insert(direction_for_message(&account, &raw).to_string());
            }
        }
        let direction = if directions.is_empty() { "unknown".to_string() } else if directions.len() == 1 { directions.iter().next().cloned().unwrap_or_default() } else { "mixed".into() };
        let mut items_stmt = db.prepare(
            "SELECT i.ordinal,i.raw_description,i.name,i.article,i.manufacturer,i.quantity,i.unit,i.attributes_json,i.confidence,
                    (SELECT json_group_array(json_object('field',e.field,'blockId',e.block_id,'cellId',e.cell_id,'excerpt',e.excerpt)) FROM sales_item_evidence e WHERE e.item_id=i.id)
             FROM sales_request_items i WHERE i.request_id=?1 ORDER BY i.ordinal LIMIT 500",
        ).map_err(|e| e.to_string())?;
        let items = items_stmt.query_map([request_id], |r| Ok(json!({
            "ordinal": r.get::<_,i64>(0)?, "rawDescription": r.get::<_,String>(1)?, "name": r.get::<_,Option<String>>(2)?,
            "article": r.get::<_,Option<String>>(3)?, "manufacturer": r.get::<_,Option<String>>(4)?,
            "quantity": r.get::<_,Option<String>>(5)?, "unit": r.get::<_,Option<String>>(6)?,
            "attributes": serde_json::from_str::<Value>(&r.get::<_,String>(7)?).unwrap_or_else(|_| json!({})),
            "confidence": r.get::<_,Option<f64>>(8)?,
            "evidence": serde_json::from_str::<Value>(&r.get::<_,String>(9)?).unwrap_or_else(|_| json!([])),
        }))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
        let mut reasons: Vec<String> = Vec::new();
        if class_status.as_deref() == Some("rejected") || req_status == "rejected" { reasons.push("rejected_by_user".into()); }
        if kind == "unknown" { reasons.push("classification_unknown".into()); }
        if source_count == 0 { reasons.push("missing_source".into()); }
        if kind != "unknown" && number.as_deref().unwrap_or("").trim().is_empty() { reasons.push("missing_number".into()); }
        if kind != "unknown" && customer.as_deref().unwrap_or("").trim().is_empty() { reasons.push("missing_customer".into()); }
        if matches!(kind.as_str(), "request" | "commercial_offer" | "specification") && items.is_empty() { reasons.push("items_missing".into()); }
        let included = reasons.is_empty();
        let fact = json!({
            "type": "sales_document",
            "documentType": doc_type,
            "origin": "document_intel",
            "included": included,
            "exclusionReasons": reasons,
            "requiresReview": !included || class_status.as_deref() == Some("auto") && manual == false && kind == "unknown",
            "requestId": request_id,
            "documentId": document_id,
            "classificationKind": kind,
            "classificationStatus": class_status,
            "confidence": confidence,
            "status": req_status,
            "manualPriority": manual,
            "customerName": customer,
            "externalNumber": number,
            "requestedDeliveryDate": delivery,
            "comment": comment,
            "direction": direction,
            "isRevenue": false,
            "accountKeys": accounts_joined,
            "fields": fields,
            "items": items,
            "sourceCount": source_count,
        });
        if !included {
            review.push(json!({
                "kind": if reasons.iter().any(|r| r == "rejected_by_user") { "rejected_document" } else { "incomplete_commercial_document" },
                "reference": format!("sales_request:{}", request_id),
                "documentId": document_id, "documentType": doc_type, "reasons": reasons,
            }));
        }
        facts.push(fact);
    }
    Ok((facts, review))
}

fn document_review_items(db: &Connection) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut stmt = db.prepare(
        "SELECT d.id,coalesce(a.filename,''),coalesce(l.account,''),coalesce(l.folder,''),
                (SELECT e.status FROM document_extractions e WHERE e.document_id=d.id ORDER BY e.id DESC LIMIT 1),
                (SELECT r.status FROM ocr_runs r WHERE r.document_id=d.id ORDER BY r.id DESC LIMIT 1),
                EXISTS(SELECT 1 FROM document_classifications c WHERE c.document_id=d.id)
         FROM documents d JOIN attachments a ON a.id=d.attachment_id
         LEFT JOIN mail_locations l ON l.message_id=a.message_id
         ORDER BY d.id LIMIT 5000",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((
        r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?, r.get::<_,String>(3)?,
        r.get::<_,Option<String>>(4)?, r.get::<_,Option<String>>(5)?, r.get::<_,bool>(6)?,
    ))).map_err(|e| e.to_string())?;
    for row in rows {
        let (document_id, filename, account, folder, extraction, ocr, classified) = row.map_err(|e| e.to_string())?;
        let mut reasons = Vec::new();
        if extraction.as_deref() == Some("failed") { reasons.push("extraction_failed"); }
        if extraction.is_none() && ocr.as_deref() == Some("failed") { reasons.push("ocr_failed"); }
        if extraction.as_deref() == Some("completed") || ocr.as_deref() == Some("completed") {
            if !classified { reasons.push("classification_missing"); }
        }
        if !reasons.is_empty() {
            out.push(json!({
                "kind": if reasons.contains(&"extraction_failed") || reasons.contains(&"ocr_failed") { "extraction_failure" } else { "classification_pending" },
                "reference": format!("document:{}", document_id),
                "documentId": document_id, "filename": filename, "accountKey": account, "folder": folder,
                "reasons": reasons,
            }));
        }
    }
    Ok(out)
}

pub(super) fn coverage(db: &Connection) -> Result<Value, String> {
    let scalar = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0) };
    let period: (Option<i64>, Option<i64>) = db.query_row("SELECT min(date_utc),max(date_utc) FROM local_mail", [], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
    let mut folders = Vec::new();
    {
        let mut stmt = db.prepare(
            "SELECT lm.account,lm.local_folder,count(DISTINCT lm.id),
                    count(DISTINCT d.id),
                    count(DISTINCT CASE WHEN EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.status='completed') THEN d.id END),
                    count(DISTINCT CASE WHEN EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.status='failed') THEN d.id END),
                    count(DISTINCT CASE WHEN c.id IS NOT NULL THEN c.id END)
             FROM local_mail lm
             LEFT JOIN mail_locations l ON l.account=lm.account AND l.folder=lm.folder AND l.validity=lm.validity AND l.uid=lm.uid
             LEFT JOIN attachments a ON a.message_id=l.message_id
             LEFT JOIN documents d ON d.attachment_id=a.id
             LEFT JOIN document_classifications c ON c.document_id=d.id
             GROUP BY lm.account,lm.local_folder ORDER BY lm.account,lm.local_folder",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| Ok(json!({
            "accountKey": r.get::<_,String>(0)?, "folder": r.get::<_,String>(1)?, "messages": r.get::<_,i64>(2)?,
            "documents": r.get::<_,i64>(3)?, "extracted": r.get::<_,i64>(4)?, "extractionFailed": r.get::<_,i64>(5)?, "classified": r.get::<_,i64>(6)?,
        }))).map_err(|e| e.to_string())?;
        for row in rows { folders.push(row.map_err(|e| e.to_string())?); }
    }
    let mut extraction_status = Vec::new();
    {
        let mut stmt = db.prepare("SELECT status,count(*) FROM document_extractions GROUP BY status").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| Ok(json!({"status": r.get::<_,String>(0)?, "count": r.get::<_,i64>(1)?}))).map_err(|e| e.to_string())?;
        for row in rows { extraction_status.push(row.map_err(|e| e.to_string())?); }
    }
    let mut classification_kinds = Vec::new();
    {
        let mut stmt = db.prepare("SELECT kind,status,count(*) FROM document_classifications GROUP BY kind,status ORDER BY kind,status").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| Ok(json!({"kind": r.get::<_,String>(0)?, "status": r.get::<_,String>(1)?, "count": r.get::<_,i64>(2)?}))).map_err(|e| e.to_string())?;
        for row in rows { classification_kinds.push(row.map_err(|e| e.to_string())?); }
    }
    let (invoices, invoice_review) = canonical_invoices(db)?;
    let (sales, sales_review) = canonical_sales(db)?;
    let document_review = document_review_items(db)?;
    let invoice_currencies: BTreeMap<String, i64> = {
        let mut map = BTreeMap::new();
        for fact in &invoices {
            if fact.get("included").and_then(|v| v.as_bool()) == Some(true) {
                let currency = fact.get("currency").and_then(|v| v.as_str()).unwrap_or("UNKNOWN").to_string();
                let total = fact.get("totalMinor").and_then(|v| v.as_i64()).unwrap_or(0);
                *map.entry(currency).or_insert(0) += total;
            }
        }
        map
    };
    let included_invoices = invoices.iter().filter(|f| f.get("included").and_then(|v| v.as_bool()) == Some(true)).count();
    let included_sales = sales.iter().filter(|f| f.get("included").and_then(|v| v.as_bool()) == Some(true)).count();
    Ok(json!({
        "period": match period { (Some(from), Some(to)) => json!({"from":from,"to":to}), _ => Value::Null },
        "accountsFolders": folders,
        "extractionStatus": extraction_status,
        "ocrRuns": {
            "completed": scalar("SELECT count(*) FROM ocr_runs WHERE status='completed'"),
            "failed": scalar("SELECT count(*) FROM ocr_runs WHERE status='failed'"),
            "pending": scalar("SELECT count(*) FROM ocr_runs WHERE status IN ('pending','running')"),
        },
        "classifications": classification_kinds,
        "salesRequests": scalar("SELECT count(*) FROM sales_requests"),
        "salesRequestItems": scalar("SELECT count(*) FROM sales_request_items"),
        "salesManualEdits": scalar("SELECT count(*) FROM sales_manual_edits"),
        "documentClassifications": scalar("SELECT count(*) FROM document_classifications"),
        "invoices": {
            "canonicalFacts": invoices.len(), "includedFacts": included_invoices,
            "rawInvoices": scalar("SELECT count(*) FROM invoices"),
            "revisions": scalar("SELECT count(*) FROM invoice_revisions"),
            "items": scalar("SELECT count(*) FROM invoice_items"),
            "sources": scalar("SELECT count(*) FROM invoice_sources"),
            "totalsByCurrencyMinor": invoice_currencies,
            "isRevenue": false,
        },
        "salesFacts": {"canonicalFacts": sales.len(), "includedFacts": included_sales},
        "reviewQueueCount": invoice_review.len() + sales_review.len() + document_review.len(),
        "crmVerifiedMailLinks": scalar("SELECT count(*) FROM crm_verified_mail_links"),
        "crmVerifiedContactLinks": scalar("SELECT count(*) FROM crm_verified_contact_links"),
        "missing": {
            "documentsWithoutClassification": scalar("SELECT count(*) FROM documents d WHERE NOT EXISTS(SELECT 1 FROM document_classifications c WHERE c.document_id=d.id)"),
            "classifiedUnknown": scalar("SELECT count(*) FROM document_classifications WHERE kind='unknown'"),
            "invoiceUnknownCurrency": scalar("SELECT count(*) FROM invoice_revisions WHERE currency='UNKNOWN'"),
            "invoicesWithoutSource": scalar("SELECT count(*) FROM invoice_revisions r WHERE NOT EXISTS(SELECT 1 FROM invoice_sources s WHERE s.revision_id=r.id)"),
            "salesWithoutSource": scalar("SELECT count(*) FROM sales_requests r WHERE NOT EXISTS(SELECT 1 FROM sales_request_sources s WHERE s.request_id=r.id)"),
            "rejectedClassifications": scalar("SELECT count(*) FROM document_classifications WHERE status='rejected'"),
        },
    }))
}

pub(super) fn read_model(db: &Connection, limit: i64) -> Result<Value, String> {
    let limit = limit.clamp(1, 2000) as usize;
    let (mut invoices, invoice_review) = canonical_invoices(db)?;
    let (mut sales, sales_review) = canonical_sales(db)?;
    let invoice_total = invoices.len();
    let sales_total = sales.len();
    invoices.truncate(limit);
    sales.truncate(limit);
    let mut review = invoice_review;
    review.extend(sales_review);
    review.extend(document_review_items(db)?);
    let review_total = review.len();
    review.truncate(limit);
    Ok(json!({
        "invoices": invoices,
        "salesDocuments": sales,
        "reviewQueue": review,
        "truncated": {"invoices": invoice_total > invoices.len(), "salesDocuments": sales_total > sales.len(), "reviewQueue": review_total > review.len()},
        "coverage": coverage(db)?,
    }))
}

#[tauri::command(async)]
pub(super) fn commercial_read_model(limit: Option<i64>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    read_model(&db, limit.unwrap_or(500))
}

#[tauri::command(async)]
pub(super) fn commercial_coverage(app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    coverage(&db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn memory() -> Connection { super::super::open_cache(std::path::Path::new(":memory:")).unwrap() }

    fn seed_base(db: &Connection, account: &str, from: &str) -> String {
        let account_key = serde_json::json!(["imap.example.test", 993, account]).to_string();
        let msg_id = format!("m-{}-{}", account, from.replace('@', "-"));
        let raw = format!("From: {from}\r\nTo: {account}\r\nSubject: Invoice\r\n\r\nBody").into_bytes();
        db.execute("INSERT OR IGNORE INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)", params![msg_id, account_key, raw]).unwrap();
        db.execute("INSERT OR IGNORE INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'Sent',1,1,?2)", params![account_key, msg_id]).unwrap();
        db.execute("INSERT OR IGNORE INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES(?1,'Sent',1,1,'Sent',0,unixepoch())", [&account_key]).unwrap();
        db.execute("INSERT OR IGNORE INTO attachments(id,message_id,part_path,filename,mime_type,content) VALUES(1,?1,'1','invoice.pdf','application/pdf',x'00')", [&msg_id]).unwrap();
        db.execute("INSERT OR IGNORE INTO document_extractions(document_id,extractor,version,status) SELECT id,'pdf','7','completed' FROM documents WHERE attachment_id=1", []).unwrap();
        msg_id
    }

    fn seed_orgs(db: &Connection) {
        for (id, inn, name) in [(1_i64, "0000000000", "Internal supplier"), (2, "500100732259", "Buyer A"), (3, "7728168971", "Buyer B")] {
            db.execute("INSERT OR IGNORE INTO organizations(id,inn,name) VALUES(?1,?2,?3)", params![id, inn, name]).unwrap();
        }
        db.execute("INSERT OR IGNORE INTO own_organizations(organization_id) VALUES(1)", []).unwrap();
    }

    fn insert_invoice(db: &Connection, invoice_id: i64, number: &str, supplier_id: i64, revision_id: i64, buyer_id: i64, date: &str, currency: &str, total: i64, fingerprint: &str, msg_id: &str, attachment_id: i64, supplier_inn: Option<&str>) {
        db.execute("INSERT OR IGNORE INTO invoices(id,supplier_id,number) VALUES(?1,?2,?3)", params![invoice_id, supplier_id, number]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_revisions(id,invoice_id,buyer_id,invoice_date,content_fingerprint,currency,total_minor,vat_minor,supplier_inn) VALUES(?1,?2,?3,?4,?5,?6,?7,0,?8)", params![revision_id, invoice_id, buyer_id, date, fingerprint, currency, total, supplier_inn]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_items(revision_id,ordinal,code,name,quantity,unit,unit_price,total_minor,vat_rate,vat_minor) VALUES(?1,1,'00001','Item','1','шт','100.00',?2,'0%',0)", params![revision_id, total]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_sources(revision_id,message_id,attachment_id) VALUES(?1,?2,?3)", params![revision_id, msg_id, attachment_id]).unwrap();
    }

    #[test]
    fn canonical_invoices_distinguish_numbers_versions_currencies_and_cross_accounts() {
        let db = memory();
        let m1 = seed_base(&db, "alex@example.test", "alex@example.test");
        seed_orgs(&db);
        // Same number 1001 in different years/buyers within one account: separate facts and collision review.
        insert_invoice(&db, 1, "1001", 1, 1, 2, "2025-03-01", "RUB", 100000, "fp1", &m1, 1, Some("7707083893"));
        insert_invoice(&db, 1, "1001", 1, 2, 3, "2026-03-01", "RUB", 200000, "fp2", &m1, 1, Some("7707083893"));
        let (facts, review) = canonical_invoices(&db).unwrap();
        assert_eq!(facts.len(), 2, "same number different buyer/year must not merge");
        assert!(review.is_empty(), "yearly numbering reset is not a collision");
        assert!(facts.iter().all(|f| f["included"] == true && f["numberCollision"] == false));

        // Same number same year but different buyer is a real collision and needs review.
        insert_invoice(&db, 1, "1001", 1, 3, 2, "2026-05-01", "RUB", 300000, "fp3", &m1, 1, Some("7707083893"));
        let (collision_facts, collision_review) = canonical_invoices(&db).unwrap();
        assert!(collision_review.iter().any(|r| r["kind"] == "invoice_number_collision"));
        let collided = collision_facts.iter().filter(|f| f["year"] == "2026").collect::<Vec<_>>();
        assert!(collided.iter().all(|f| f["included"] == false && f["numberCollision"] == true));

        // Same invoice version updated: one canonical fact, latest total only, versions retained, not summed.
        let db2 = memory();
        let m2 = seed_base(&db2, "alex@example.test", "alex@example.test");
        seed_orgs(&db2);
        insert_invoice(&db2, 1, "2001", 1, 1, 2, "2026-01-01", "RUB", 100000, "v1", &m2, 1, Some("7707083893"));
        insert_invoice(&db2, 1, "2001", 1, 2, 2, "2026-01-02", "RUB", 150000, "v2", &m2, 1, Some("7707083893"));
        let (facts2, review2) = canonical_invoices(&db2).unwrap();
        assert_eq!(facts2.len(), 1);
        assert_eq!(facts2[0]["totalMinor"], 150000, "only latest revision amount is used, not sum");
        assert_eq!(facts2[0]["revisionCount"], 2);
        assert_eq!(facts2[0]["included"], true);
        assert!(review2.is_empty());

        // Different currency missing and incoming direction are excluded with reasons.
        let db3 = memory();
        let m3 = seed_base(&db3, "alex@example.test", "client@example.test");
        seed_orgs(&db3);
        insert_invoice(&db3, 1, "3001", 1, 1, 2, "2026-01-01", "UNKNOWN", 10000, "u1", &m3, 1, Some("7707083893"));
        let (facts3, review3) = canonical_invoices(&db3).unwrap();
        assert_eq!(facts3[0]["included"], false);
        let reasons = facts3[0]["exclusionReasons"].as_array().unwrap();
        assert!(reasons.iter().any(|r| r == "missing_currency"));
        assert!(reasons.iter().any(|r| r.as_str().unwrap_or("").contains("incoming")));
        assert!(review3.len() == 1);

        // Cross-account isolation: same number/year/buyer in another account stays a separate fact.
        let db4 = memory();
        let ma = seed_base(&db4, "alex@example.test", "alex@example.test");
        seed_orgs(&db4);
        insert_invoice(&db4, 1, "4001", 1, 1, 2, "2026-01-01", "RUB", 10000, "a1", &ma, 1, Some("7707083893"));
        let account_b = serde_json::json!(["imap.example.test", 993, "bob@example.test"]).to_string();
        db4.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m-b',?1,?2)", params![account_b, b"From: bob@example.test\r\nTo: bob@example.test\r\n\r\nBody"]).unwrap();
        db4.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'Sent',1,1,'m-b')", [&account_b]).unwrap();
        db4.execute("INSERT INTO attachments(id,message_id,part_path,filename,mime_type,content) VALUES(2,'m-b','1','invoice.pdf','application/pdf',x'00')", []).unwrap();
        insert_invoice(&db4, 1, "4001", 1, 2, 2, "2026-01-01", "RUB", 30000, "a2", "m-b", 2, Some("7707083893"));
        let (facts4, _) = canonical_invoices(&db4).unwrap();
        assert_eq!(facts4.len(), 2, "accounts are not merged");
        let accounts: BTreeSet<String> = facts4.iter().filter_map(|f| f["accountKey"].as_str().map(str::to_string)).collect();
        assert_eq!(accounts, BTreeSet::from(["[\"imap.example.test\",993,\"alex@example.test\"]".to_string(), account_b]));
    }

    #[test]
    fn sales_facts_preserve_manual_priority_rejections_and_coverage() {
        let db = memory();
        seed_orgs(&db);
        let msg_id = seed_base(&db, "alex@example.test", "client@example.test");
        let _account_key = serde_json::json!(["imap.example.test", 993, "alex@example.test"]).to_string();
        db.execute("INSERT INTO sales_requests(id,document_id,status,customer_name,external_number,requested_delivery_date) VALUES(1,1,'draft','Manual Buyer','42','2026-02-01')", []).unwrap();
        db.execute("INSERT INTO document_classifications(document_id,kind,confidence,reasons_json,fields_json,fingerprint,version,status) VALUES(1,'request',0.85,'[]','[{\"field\":\"customer_name\",\"value\":\"Manual Buyer\",\"manual\":true,\"originalValue\":\"Old\"}]','fp','1','verified')", []).unwrap();
        db.execute("INSERT INTO sales_request_sources(request_id,message_id,extraction_id) VALUES(1,?1,(SELECT id FROM document_extractions LIMIT 1))", [&msg_id]).unwrap();
        db.execute("INSERT INTO sales_request_items(request_id,ordinal,raw_description,name,quantity,unit,attributes_json,confidence) VALUES(1,1,'Bearing 2 шт','Bearing','2','шт','{}',0.9)", []).unwrap();
        db.execute("INSERT INTO sales_request_revisions(request_id,snapshot_json) VALUES(1,'{}')", []).unwrap();
        let (sales, review) = canonical_sales(&db).unwrap();
        assert_eq!(sales.len(), 1);
        assert_eq!(sales[0]["included"], true);
        assert_eq!(sales[0]["manualPriority"], true);
        assert_eq!(sales[0]["direction"], "incoming");
        assert_eq!(sales[0]["documentType"], "request");
        assert!(review.is_empty());

        // Rejected classification is excluded and placed into review with reason.
        db.execute("UPDATE document_classifications SET status='rejected' WHERE document_id=1", []).unwrap();
        let (sales2, review2) = canonical_sales(&db).unwrap();
        assert_eq!(sales2[0]["included"], false);
        assert!(sales2[0]["exclusionReasons"].as_array().unwrap().iter().any(|r| r == "rejected_by_user"));
        assert!(review2.iter().any(|r| r["kind"] == "rejected_document"));

        // Missing number is surfaced as incomplete review item.
        db.execute("UPDATE document_classifications SET status='auto' WHERE document_id=1", []).unwrap();
        db.execute("UPDATE sales_requests SET external_number=NULL WHERE id=1", []).unwrap();
        let (_, review3) = canonical_sales(&db).unwrap();
        assert!(review3.iter().any(|r| r["reasons"].as_array().unwrap().iter().any(|x| x == "missing_number")));

        let coverage = coverage(&db).unwrap();
        assert_eq!(coverage["salesManualEdits"], 0);
        assert_eq!(coverage["documentClassifications"], 1);
        assert!(coverage["accountsFolders"].as_array().unwrap().len() >= 1);

    }
}
