//! Canonical read-model of commercial facts over existing CRM/document tables.
//! No parallel catalog/CRM is created; facts are computed from invoices,
//! invoice_revisions/items/sources and sales_requests/items/evidence/revisions.
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if version >= 29 { return Ok(db); }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        if version < 27 {
            let has_column: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('invoice_revisions') WHERE name='supplier_inn')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
            if !has_column {
                db.execute_batch(include_str!("../migrations/0027_commercial_identity.sql")).map_err(|e| e.to_string())?;
            }
            db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(27)", []).map_err(|e| e.to_string())?;
        }
        if version < 28 {
            db.execute_batch(include_str!("../migrations/0028_control.sql")).map_err(|e| e.to_string())?;
            db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(28)", []).map_err(|e| e.to_string())?;
        }
        db.execute_batch(include_str!("../migrations/0029_counterparty_reports.sql")).map_err(|e| e.to_string())?;
        db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(29)", []).map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=29;").map_err(|e| e.to_string())?;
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

/// Direction is derived only from confirmed sender metadata in stored headers.
/// Missing metadata yields "unknown" instead of loading/parsing the full EML.
fn direction_from_senders<'a>(
    account_key: &str,
    addresses: impl IntoIterator<Item = &'a str>,
) -> &'static str {
    let Some(login) = account_login(account_key) else { return "unknown"; };
    let mut any = false;
    for address in addresses {
        let address = address.trim();
        if address.is_empty() { continue; }
        any = true;
        if address.eq_ignore_ascii_case(&login) { return "outgoing_confirmed"; }
    }
    if any { "incoming" } else { "unknown" }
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
    source_addresses: Option<String>,
    attachment_id: Option<i64>,
}

fn load_invoice_rows(db: &Connection, number: Option<&str>) -> Result<Vec<InvoiceRevisionRow>, String> {
    let sql = format!(
        "SELECT i.id,i.number,i.supplier_id,o.name,o.inn,r.id,r.buyer_id,b.inn,b.name,r.buyer_kpp,r.supplier_kpp,
                r.invoice_date,r.currency,r.total_minor,r.vat_minor,r.content_fingerprint,r.supplier_inn,
                s.message_id,m.account,s.attachment_id,
                (SELECT group_concat(CASE WHEN trim(coalesce(json_extract(h.payload,'$.address'),''))='' THEN NULL ELSE trim(json_extract(h.payload,'$.address')) END, char(31))
                 FROM mail_locations l JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid
                 WHERE l.message_id=s.message_id AND l.account=m.account)
         FROM invoices i
         JOIN invoice_revisions r ON r.invoice_id=i.id
         JOIN organizations o ON o.id=i.supplier_id
         JOIN organizations b ON b.id=r.buyer_id
         LEFT JOIN invoice_sources s ON s.revision_id=r.id
         LEFT JOIN mail_messages m ON m.id=s.message_id
         WHERE {}
         ORDER BY i.id,r.id,s.id",
        if number.is_some() { "i.number=?1" } else { "?1 IS NULL" },
    );
    let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([number], |r| Ok(InvoiceRevisionRow {
        invoice_id: r.get(0)?, number: r.get(1)?, supplier_id: r.get(2)?, supplier_name: r.get(3)?, supplier_inn: r.get(16)?,
        revision_id: r.get(5)?, buyer_id: r.get(6)?, buyer_inn: r.get(7)?, buyer_name: r.get(8)?,
        buyer_kpp: r.get(9)?, supplier_kpp: r.get(10)?, invoice_date: r.get(11)?, currency: r.get(12)?,
        total_minor: r.get(13)?, vat_minor: r.get(14)?, fingerprint: r.get(15)?,
        source_message_id: r.get(17)?, source_account: r.get(18)?, attachment_id: r.get(19)?, source_addresses: r.get(20)?,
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
    crate::commercial_memory::read_invoices(db)
}

pub(super) fn canonical_invoices_live(db: &Connection, number: Option<&str>) -> Result<(Vec<Value>, Vec<Value>), String> {
    let rows = load_invoice_rows(db, number)?;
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
            if let (Some(acc), Some(addrs)) = (row.source_account.as_deref(), row.source_addresses.as_deref()) {
                group.directions.insert(direction_from_senders(acc, addrs.split('\u{1f}')).to_string());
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
    let mut group_counts: BTreeMap<i64, usize> = BTreeMap::new();
    for group in groups.values() { *group_counts.entry(group.invoice_id).or_default() += 1; }
    let mut facts = Vec::new();
    let mut review = Vec::new();
    for group in groups.values() {
        // Newest document date wins; revision id is only a tiebreaker. An older
        // revision imported later must not replace a newer revision.
        let latest_rev_id = group.revisions.iter()
            .max_by(|(id_a, (date_a, ..)), (id_b, (date_b, ..))| date_a.cmp(date_b).then(id_a.cmp(id_b)))
            .map(|(id, _)| *id).unwrap_or(0);
        let (latest_date, latest_total, latest_vat, _latest_fp) = group.revisions.get(&latest_rev_id).cloned().unwrap_or_default();
        let source_account = group.accounts.iter().next().cloned().unwrap_or_default();
        let group_year: String = group.invoice_date.chars().take(4).collect();
        let reference = if group_counts.get(&group.invoice_id).copied().unwrap_or(0) > 1 {
            let account_hash = crate::ocr::sha256_hex(source_account.as_bytes());
            let currency = if group.currency.is_empty() { "UNKNOWN".to_string() } else { group.currency.replace(':', "_") };
            format!("invoice:{}:{}:{}:{}:{}:{}", group.invoice_id, group.number, group_year, group.buyer_id, currency, &account_hash[..8])
        } else {
            format!("invoice:{}:{}", group.invoice_id, group.number)
        };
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
            "dateUtc": latest_date.get(..).and_then(date_to_unix_utc).unwrap_or(0),
            "reference": reference,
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
                "reference": reference,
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
    crate::commercial_memory::read_sales(db)
}

pub(super) fn canonical_sales_live(db: &Connection, request: Option<i64>) -> Result<(Vec<Value>, Vec<Value>), String> {
    let sql = format!(
        "SELECT r.id,r.document_id,r.status,r.customer_name,r.external_number,r.requested_delivery_date,r.comment,
                c.kind,c.confidence,c.status,c.fields_json,c.extraction_id,
                (SELECT count(*) FROM sales_manual_edits m WHERE m.document_id=r.document_id),
                (SELECT count(*) FROM sales_request_sources s WHERE s.request_id=r.id),
                CASE WHEN r.document_id IS NULL AND ar.provider='local-rules' AND ar.prompt_version='mail-request-v1' AND ar.status='completed' THEN ar.result_json ELSE NULL END
         FROM sales_requests r LEFT JOIN document_classifications c ON c.document_id=r.document_id
         LEFT JOIN analysis_runs ar ON ar.id=r.analysis_run_id WHERE {} ORDER BY r.id",
        if request.is_some() { "r.id=?1" } else { "?1 IS NULL" },
    );
    let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([request], |r| Ok((
        r.get::<_,i64>(0)?, r.get::<_,Option<i64>>(1)?, r.get::<_,String>(2)?, r.get::<_,Option<String>>(3)?, r.get::<_,Option<String>>(4)?,
        r.get::<_,Option<String>>(5)?, r.get::<_,Option<String>>(6)?, r.get::<_,Option<String>>(7)?, r.get::<_,Option<f64>>(8)?,
        r.get::<_,Option<String>>(9)?, r.get::<_,Option<String>>(10)?, r.get::<_,Option<i64>>(11)?, r.get::<_,i64>(12)?, r.get::<_,i64>(13)?, r.get::<_,Option<String>>(14)?,
    ))).map_err(|e| e.to_string())?;
    let mut facts = Vec::new();
    let mut review = Vec::new();
    for row in rows {
        let (request_id, document_id, req_status, customer, number, delivery, comment, kind, confidence, class_status, fields_json, _extraction, manual_edits, source_count, mail_result) = row.map_err(|e| e.to_string())?;
        let mail_analysis = mail_result.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()).filter(|v| v["kind"] == "request" && v["requirements"].as_array().is_some_and(|r| !r.is_empty()));
        let mail_request = mail_analysis.is_some();
        let kind = if mail_request { "request".into() } else { kind.unwrap_or_else(|| "unknown".into()) };
        let class_status = if mail_request { Some("auto".into()) } else { class_status };
        let doc_type = classification_kind(db, document_id, &kind)?;
        let fields: Vec<Value> = fields_json.as_deref().and_then(|raw| serde_json::from_str::<Vec<Value>>(raw).ok()).unwrap_or_default();
        let manual = manual_edits > 0 || fields.iter().any(|f| f.get("manual").and_then(|v| v.as_bool()).unwrap_or(false));
        let mut directions: BTreeSet<String> = BTreeSet::new();
        let mut source_messages: BTreeSet<String> = BTreeSet::new();
        let mut source_accounts: BTreeSet<String> = BTreeSet::new();
        let mut date_utc: i64 = 0;
        {
            let mut src_stmt = db.prepare("SELECT l.account,
                    (SELECT group_concat(CASE WHEN trim(coalesce(json_extract(h.payload,'$.address'),''))='' THEN NULL ELSE trim(json_extract(h.payload,'$.address')) END, char(31))
                     FROM headers h WHERE h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid),
                    m.id,coalesce(lm.date_utc,0)
                 FROM sales_request_sources s
                 JOIN mail_locations l ON l.message_id=s.message_id
                 JOIN mail_messages m ON m.id=s.message_id
                 LEFT JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid
                 WHERE s.request_id=?1").map_err(|e| e.to_string())?;
            let src_rows = src_stmt.query_map([request_id], |r| Ok((r.get::<_,String>(0)?, r.get::<_,Option<String>>(1)?, r.get::<_,String>(2)?, r.get::<_,i64>(3)?))).map_err(|e| e.to_string())?;
            for src in src_rows {
                let (account, addresses, message_id, date) = src.map_err(|e| e.to_string())?;
                let direction = match addresses.as_deref() {
                    Some(addrs) => direction_from_senders(&account, addrs.split('\u{1f}')),
                    None => "unknown",
                };
                directions.insert(direction.to_string());
                source_messages.insert(message_id);
                source_accounts.insert(account);
                date_utc = date_utc.max(date);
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
        if mail_request {
            // A plain mail request is a demand, not an invoice or a formally
            // numbered document. Missing customer/line items do not disprove it.
            if direction != "incoming" { reasons.push("direction_not_confirmed".into()); }
            if source_messages.is_empty() || date_utc <= 0 { reasons.push("missing_mail_source".into()); }
        } else {
            if kind != "unknown" && number.as_deref().unwrap_or("").trim().is_empty() { reasons.push("missing_number".into()); }
            if kind != "unknown" && customer.as_deref().unwrap_or("").trim().is_empty() { reasons.push("missing_customer".into()); }
            if matches!(kind.as_str(), "request" | "commercial_offer" | "specification") && items.is_empty() { reasons.push("items_missing".into()); }
        }
        let included = reasons.is_empty();
        let fact = json!({
            "type": "sales_document",
            "documentType": doc_type,
            "origin": if mail_request { "mail_text" } else { "document_intel" },
            "requirements": mail_analysis.as_ref().and_then(|v| v.get("requirements")).cloned().unwrap_or_else(|| json!([])),
            "included": included,
            "exclusionReasons": reasons,
            "requiresReview": !included || class_status.as_deref() == Some("auto") && manual == false && kind == "unknown",
            "requestId": request_id,
            "documentId": document_id,
            "reference": format!("sales_request:{}", request_id),
            "dateUtc": date_utc,
            "sourceMessages": source_messages,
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
            "accountKeys": source_accounts,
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

struct CoverageInput {
    invoice_total: usize,
    included_invoices: usize,
    invoice_currencies: BTreeMap<String, i64>,
    sales_total: usize,
    included_sales: usize,
    review_queue_count: usize,
}

fn summarize_canonical(invoices: &[Value], sales: &[Value], review_queue_count: usize) -> CoverageInput {
    let mut invoice_currencies: BTreeMap<String, i64> = BTreeMap::new();
    let mut included_invoices = 0;
    for fact in invoices {
        if fact.get("included").and_then(|v| v.as_bool()) == Some(true) {
            included_invoices += 1;
            let currency = fact.get("currency").and_then(|v| v.as_str()).unwrap_or("UNKNOWN").to_string();
            let total = fact.get("totalMinor").and_then(|v| v.as_i64()).unwrap_or(0);
            *invoice_currencies.entry(currency).or_insert(0) += total;
        }
    }
    let included_sales = sales.iter().filter(|f| f.get("included").and_then(|v| v.as_bool()) == Some(true)).count();
    CoverageInput {
        invoice_total: invoices.len(),
        included_invoices,
        invoice_currencies,
        sales_total: sales.len(),
        included_sales,
        review_queue_count,
    }
}

fn summarize_facts(facts: &[AnalyticsFact], review_queue_count: usize) -> CoverageInput {
    let mut invoice_currencies: BTreeMap<String, i64> = BTreeMap::new();
    let mut invoice_total = 0;
    let mut included_invoices = 0;
    let mut sales_total = 0;
    let mut included_sales = 0;
    for fact in facts {
        if fact.is_invoice {
            invoice_total += 1;
            if fact.included {
                included_invoices += 1;
                *invoice_currencies.entry(fact.currency.clone()).or_insert(0) += fact.total_minor;
            }
        } else {
            sales_total += 1;
            if fact.included { included_sales += 1; }
        }
    }
    CoverageInput {
        invoice_total,
        included_invoices,
        invoice_currencies,
        sales_total,
        included_sales,
        review_queue_count,
    }
}

pub(super) fn coverage(db: &Connection) -> Result<Value, String> {
    coverage_with(db, None)
}

fn coverage_with(db: &Connection, precomputed: Option<&CoverageInput>) -> Result<Value, String> {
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
    let computed;
    let summary = match precomputed {
        Some(summary) => summary,
        None => {
            let (invoices, invoice_review) = canonical_invoices(db)?;
            let (sales, sales_review) = canonical_sales(db)?;
            let document_review = document_review_items(db)?;
            computed = summarize_canonical(
                &invoices,
                &sales,
                invoice_review.len() + sales_review.len() + document_review.len(),
            );
            &computed
        }
    };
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
            "canonicalFacts": summary.invoice_total, "includedFacts": summary.included_invoices,
            "rawInvoices": scalar("SELECT count(*) FROM invoices"),
            "revisions": scalar("SELECT count(*) FROM invoice_revisions"),
            "items": scalar("SELECT count(*) FROM invoice_items"),
            "sources": scalar("SELECT count(*) FROM invoice_sources"),
            "totalsByCurrencyMinor": summary.invoice_currencies.clone(),
            "isRevenue": false,
        },
        "salesFacts": {"canonicalFacts": summary.sales_total, "includedFacts": summary.included_sales},
        "reviewQueueCount": summary.review_queue_count,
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
    let document_review = document_review_items(db)?;
    let coverage_input = summarize_canonical(
        &invoices,
        &sales,
        invoice_review.len() + sales_review.len() + document_review.len(),
    );
    let invoice_total = invoices.len();
    let sales_total = sales.len();
    invoices.truncate(limit);
    sales.truncate(limit);
    let mut review = invoice_review;
    review.extend(sales_review);
    review.extend(document_review);
    let review_total = review.len();
    review.truncate(limit);
    Ok(json!({
        "invoices": invoices,
        "salesDocuments": sales,
        "reviewQueue": review,
        "truncated": {"invoices": invoice_total > invoices.len(), "salesDocuments": sales_total > sales.len(), "reviewQueue": review_total > review.len()},
        "coverage": coverage_with(db, Some(&coverage_input))?,
    }))
}


fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month as i64 + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub(super) fn date_to_unix_utc(date: &str) -> Option<i64> {
    let date = date.trim();
    if date.len() < 10 { return None; }
    let year = date.get(0..4)?.parse::<i64>().ok()?;
    let month = date.get(5..7)?.parse::<u32>().ok()?;
    let day = date.get(8..10)?.parse::<u32>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || !(1900..=9999).contains(&year) { return None; }
    Some(days_from_civil(year, month, day) * 86_400)
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

pub(super) fn date_from_unix_utc(unix: i64) -> String {
    let (y, m, d) = civil_from_days(unix.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct AnalyticsFilter {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub account_key: Option<String>,
    pub manager_id: Option<i64>,
    pub manager_names: Option<Vec<String>>,
    pub manager_ids: Option<Vec<i64>>,
    pub organization_id: Option<i64>,
    pub document_type: Option<String>,
    pub currency: Option<String>,
}

#[derive(Clone)]
struct OrgInfo { name: Option<String>, inn: String, manager_id: Option<i64>, manager_name: Option<String> }

#[derive(Clone)]
struct AnalyticsFact {
    value: Value,
    reference: String,
    is_invoice: bool,
    invoice_factura: bool,
    document_type: String,
    date: i64,
    currency: String,
    total_minor: i64,
    organization_id: Option<i64>,
    organization_name: Option<String>,
    organization_inn: Option<String>,
    manager_id: Option<i64>,
    manager_name: Option<String>,
    account_keys: Vec<String>,
    included: bool,
}

#[derive(Default, Clone)]
struct CurrencyTotal { count: i64, total_minor: i64 }

#[derive(Default)]
struct RangeMetrics {
    invoices: i64,
    invoice_factura: i64,
    offers: i64,
    requests: i64,
    contracts: i64,
    specifications: i64,
    organizations: BTreeSet<i64>,
    invoice_by_currency: BTreeMap<String, CurrencyTotal>,
    factura_by_currency: BTreeMap<String, CurrencyTotal>,
}

impl RangeMetrics {
    fn add(&mut self, fact: &AnalyticsFact) {
        if !fact.included { return; }
        if fact.is_invoice {
            if fact.invoice_factura {
                self.invoice_factura += 1;
                let entry = self.factura_by_currency.entry(fact.currency.clone()).or_default();
                entry.count += 1; entry.total_minor += fact.total_minor;
            } else {
                self.invoices += 1;
                let entry = self.invoice_by_currency.entry(fact.currency.clone()).or_default();
                entry.count += 1; entry.total_minor += fact.total_minor;
            }
        }
        match fact.document_type.as_str() {
            "commercial_offer" => self.offers += 1,
            "request" => self.requests += 1,
            "contract" => self.contracts += 1,
            "specification" => self.specifications += 1,
            _ => {}
        }
        if let Some(org) = fact.organization_id { self.organizations.insert(org); }
    }
    fn invoice_totals_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        for (currency, total) in &self.invoice_by_currency {
            map.insert(currency.clone(), json!({
                "count": total.count, "totalMinor": total.total_minor,
                "averageMinor": if total.count > 0 { total.total_minor / total.count } else { 0 },
            }));
        }
        Value::Object(map)
    }
    fn factura_totals_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        for (currency, total) in &self.factura_by_currency {
            map.insert(currency.clone(), json!({"count": total.count, "totalMinor": total.total_minor}));
        }
        Value::Object(map)
    }
    fn json(&self) -> Value {
        json!({
            "issuedInvoices": {
                "count": self.invoices, "totalsByCurrency": self.invoice_totals_json(),
                "amountUnit": "integer_minor_units", "isRevenue": false,
            },
            "invoiceFacturaUpd": {"count": self.invoice_factura, "totalsByCurrency": self.factura_totals_json()},
            "commercialOffers": self.offers,
            "requests": self.requests,
            "contracts": self.contracts,
            "specifications": self.specifications,
            "organizationsCount": self.organizations.len(),
        })
    }
}

// Never promote a free-form extraction or an obviously sentence-like CRM
// name to a customer label. Keep the CRM identity available via its INN.
fn analytics_org_name(name: Option<String>, inn: &str) -> Option<String> {
    let name = name.unwrap_or_default();
    let trimmed = name.trim();
    let lower = trimmed.to_lowercase();
    let looks_like_text = trimmed.chars().count() > 180
        || lower.starts_with("на электронной торговой площадке")
        || lower.starts_with("гарантирует")
        || lower.starts_with("отправление ")
        || lower.contains("запрещенных к пересылке")
        || trimmed.contains('\n') || trimmed.contains('\r');
    if trimmed.is_empty() || looks_like_text {
        if inn.is_empty() { None } else { Some(format!("ИНН {inn} · название требует проверки")) }
    } else { Some(trimmed.to_string()) }
}

fn load_org_catalog(db: &Connection) -> (BTreeMap<i64, OrgInfo>, BTreeMap<String, i64>, Vec<Value>) {
    let mut orgs = BTreeMap::new();
    let mut by_inn = BTreeMap::new();
    let mut options = Vec::new();
    if let Ok(mut stmt) = db.prepare("SELECT o.id,o.inn,o.name,m.id,m.name FROM organizations o LEFT JOIN crm_managers m ON m.id=o.manager_id AND m.active=1 WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM own_organizations own WHERE own.organization_id=o.id) AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id) ORDER BY o.name,o.id") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((
            r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,Option<String>>(2)?, r.get::<_,Option<i64>>(3)?, r.get::<_,Option<String>>(4)?,
        ))) {
            for row in rows.flatten() {
                let (id, inn, name, manager_id, manager_name) = row;
                if inn != "0000000000" {
                    let name = analytics_org_name(name, &inn);
                    by_inn.entry(inn.clone()).or_insert(id);
                    options.push(json!({"id": id, "name": name, "inn": inn, "managerId": manager_id, "managerName": manager_name}));
                    orgs.insert(id, OrgInfo { name, inn, manager_id, manager_name });
                }
            }
        }
    }
    (orgs, by_inn, options)
}

fn sales_request_org_map(db: &Connection) -> BTreeMap<i64, BTreeSet<i64>> {
    let mut map = BTreeMap::new();
    if let Ok(mut stmt) = db.prepare("SELECT request_id,organization_id FROM (SELECT s.request_id,v.organization_id FROM sales_request_sources s JOIN crm_verified_message_links v ON v.message_id=s.message_id UNION SELECT s.request_id,v.organization_id FROM sales_request_sources s JOIN mail_locations l ON l.message_id=s.message_id JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid JOIN crm_verified_mail_links v ON v.local_id=lm.id)") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,i64>(1)?))) {
            for (request_id, org_id) in rows.flatten() {
                map.entry(request_id).or_insert_with(BTreeSet::new).insert(org_id);
            }
        }
    }
    map
}

fn enrich_facts(
    db: &Connection,
    invoices: Vec<Value>,
    invoice_review: Vec<Value>,
    sales: Vec<Value>,
    sales_review: Vec<Value>,
) -> Result<(Vec<AnalyticsFact>, Vec<Value>), String> {
    let mut review = invoice_review;
    review.extend(sales_review);
    let (orgs, by_inn, _options) = load_org_catalog(db);
    let request_org = sales_request_org_map(db);
    let mut facts = Vec::new();
    for mut fact in invoices {
        let buyer_id = fact.pointer("/buyer/id").and_then(|v| v.as_i64()).filter(|id| orgs.contains_key(id));
        let org = buyer_id.and_then(|id| orgs.get(&id));
        let included = fact.get("included").and_then(|v| v.as_bool()).unwrap_or(false);
        let organization_name = org.and_then(|o| o.name.clone());
        let organization_inn = org.map(|o| o.inn.clone());
        if let Some(obj) = fact.as_object_mut() {
            obj.insert("organizationId".into(), json!(buyer_id));
            obj.insert("organizationName".into(), json!(organization_name.clone()));
            obj.insert("organizationInn".into(), json!(organization_inn.clone()));
            obj.insert("managerId".into(), json!(org.and_then(|o| o.manager_id)));
            obj.insert("managerName".into(), json!(org.and_then(|o| o.manager_name.clone())));
        }
        let currency = fact.get("currency").and_then(|v| v.as_str()).unwrap_or("UNKNOWN").to_string();
        let doc_type = fact.get("documentType").and_then(|v| v.as_str()).unwrap_or("payment_invoice").to_string();
        facts.push(AnalyticsFact {
            reference: fact.get("reference").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            date: fact.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0),
            total_minor: fact.get("totalMinor").and_then(|v| v.as_i64()).unwrap_or(0),
            is_invoice: true,
            invoice_factura: doc_type == "invoice_factura_upd",
            document_type: doc_type,
            currency,
            organization_id: buyer_id,
            organization_name,
            organization_inn,
            manager_id: org.and_then(|o| o.manager_id),
            manager_name: org.and_then(|o| o.manager_name.clone()),
            account_keys: fact.get("accountKey").and_then(|v| v.as_str()).map(|s| vec![s.to_string()]).unwrap_or_default(),
            included,
            value: fact,
        });
    }
    for mut fact in sales {
        let request_id = fact.get("requestId").and_then(|v| v.as_i64());
        let mut candidates = BTreeSet::new();
        if let Some(fields) = fact.get("fields").and_then(|v| v.as_array()) {
            for field in fields {
                if matches!(field.get("field").and_then(|v| v.as_str()), Some("inn" | "inns")) {
                    if let Some(value) = field.get("value").and_then(|v| v.as_str()) {
                        for digits in value.split(',').map(str::trim) {
                            if let Some(id) = by_inn.get(digits) { candidates.insert(*id); }
                        }
                    }
                }
            }
        }
        if let Some(ids) = request_id.and_then(|id| request_org.get(&id)) { candidates.extend(ids.iter().copied().filter(|id| orgs.contains_key(id))); }
        let org_id = if candidates.len() == 1 { candidates.iter().next().copied() } else { None };
        let org = org_id.and_then(|id| orgs.get(&id));
        let included = fact.get("included").and_then(|v| v.as_bool()).unwrap_or(false);
        let doc_type = fact.get("documentType").and_then(|v| v.as_str()).unwrap_or("unknown").to_string();
        let sales_org_name = org.and_then(|o| o.name.clone());
        let sales_org_inn = org.map(|o| o.inn.clone());
        if let Some(obj) = fact.as_object_mut() {
            obj.insert("organizationId".into(), json!(org_id));
            obj.insert("organizationName".into(), json!(sales_org_name.clone()));
            obj.insert("organizationInn".into(), json!(sales_org_inn.clone()));
            obj.insert("managerId".into(), json!(org.and_then(|o| o.manager_id)));
            obj.insert("managerName".into(), json!(org.and_then(|o| o.manager_name.clone())));
        }
        let account_keys = fact.get("accountKeys").and_then(|v| v.as_array()).map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        facts.push(AnalyticsFact {
            reference: fact.get("reference").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            date: fact.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0),
            total_minor: 0,
            is_invoice: false,
            invoice_factura: false,
            document_type: doc_type,
            currency: String::new(),
            organization_id: org_id,
            organization_name: sales_org_name,
            organization_inn: org.map(|o| o.inn.clone()),
            manager_id: org.and_then(|o| o.manager_id),
            manager_name: org.and_then(|o| o.manager_name.clone()),
            account_keys,
            included,
            value: fact,
        });
    }
    Ok((facts, review))
}

/// Full canonical facts, including line items and resolved customer identity.
pub(super) fn equipment_facts(db: &Connection) -> Result<Vec<Value>, String> {
    let (invoices, invoice_review) = canonical_invoices(db)?;
    let (sales, sales_review) = canonical_sales(db)?;
    let (facts, _) = enrich_facts(db, invoices, invoice_review, sales, sales_review)?;
    Ok(facts.into_iter().map(|fact| fact.value).collect())
}

fn matches_filter(fact: &AnalyticsFact, filter: &AnalyticsFilter) -> bool {
    if let Some(account) = filter.account_key.as_deref().filter(|v| !v.is_empty()) {
        if !fact.account_keys.iter().any(|key| key == account) { return false; }
    }
    if let Some(manager) = filter.manager_id { if fact.manager_id != Some(manager) { return false; } }
    if let Some(ids) = &filter.manager_ids { if !fact.manager_id.is_some_and(|id|ids.contains(&id)) { return false; } }
    if let Some(names) = &filter.manager_names { if !fact.manager_name.as_deref().is_some_and(|name| names.iter().any(|allowed| name.trim().to_lowercase() == allowed.trim().to_lowercase())) { return false; } }
    if let Some(org) = filter.organization_id { if fact.organization_id != Some(org) { return false; } }
    if let Some(doc_type) = filter.document_type.as_deref().filter(|v| !v.is_empty()) {
        if doc_type == "proposal" { if !matches!(fact.document_type.as_str(), "payment_invoice" | "commercial_offer") { return false; } }
        else if fact.document_type != doc_type { return false; }
    }
    if let Some(currency) = filter.currency.as_deref().filter(|v| !v.is_empty()) {
        if !fact.is_invoice || fact.currency != currency { return false; }
    }
    true
}

fn bucket_ranges(from: i64, to: i64) -> Vec<(i64, i64, String)> {
    let span_days = ((to - from).div_euclid(86_400)) + 1;
    let mut buckets = Vec::new();
    if span_days <= 45 {
        let mut start = from - from.rem_euclid(86_400);
        while start <= to && buckets.len() < 400 {
            let end = start + 86_399;
            buckets.push((start, end, date_from_unix_utc(start)));
            start += 86_400;
        }
    } else if span_days <= 180 {
        let mut start = from - from.rem_euclid(86_400);
        while start <= to && buckets.len() < 400 {
            let end = start + 7 * 86_400 - 1;
            buckets.push((start, end, date_from_unix_utc(start)));
            start += 7 * 86_400;
        }
    } else {
        let (mut year, mut month, _) = civil_from_days(from.div_euclid(86_400));
        let mut start = days_from_civil(year, month, 1) * 86_400;
        while start <= to && buckets.len() < 400 {
            month += 1;
            if month > 12 { month = 1; year += 1; }
            let next = days_from_civil(year, month, 1) * 86_400;
            buckets.push((start, next - 1, date_from_unix_utc(start)[..7].to_string()));
            start = next;
        }
    }
    buckets
}

fn build_dynamics(facts: &[&AnalyticsFact], from: i64, to: i64) -> Value {
    let ranges = bucket_ranges(from, to);
    let mut buckets: Vec<Value> = Vec::new();
    for (start, end, label) in ranges {
        let mut metrics = RangeMetrics::default();
        for fact in facts {
            if fact.date >= start && fact.date <= end { metrics.add(fact); }
        }
        let totals = metrics.invoice_totals_json();
        buckets.push(json!({
            "start": start, "end": end, "label": label,
            "invoiceCount": metrics.invoices, "invoiceFacturaUpd": metrics.invoice_factura,
            "invoiceTotalsByCurrency": totals,
            "commercialOffers": metrics.offers, "requests": metrics.requests,
            "contracts": metrics.contracts, "specifications": metrics.specifications,
        }));
    }
    Value::Array(buckets)
}

fn delta_percent(current: i64, previous: i64) -> Value {
    if previous == 0 { Value::Null } else { json!(((current - previous) as f64 / previous as f64 * 100.0 * 10.0).round() / 10.0) }
}

fn build_comparison(current: &RangeMetrics, previous: &RangeMetrics) -> Value {
    let count_cmp = |c: i64, p: i64| json!({"current": c, "previous": p, "delta": c - p, "percent": delta_percent(c, p)});
    let mut currencies = serde_json::Map::new();
    let keys: BTreeSet<String> = current.invoice_by_currency.keys().chain(previous.invoice_by_currency.keys()).cloned().collect();
    for key in keys {
        let c = current.invoice_by_currency.get(&key).map(|v| v.total_minor).unwrap_or(0);
        let p = previous.invoice_by_currency.get(&key).map(|v| v.total_minor).unwrap_or(0);
        currencies.insert(key, json!({"currentMinor": c, "previousMinor": p, "deltaMinor": c - p, "percent": delta_percent(c, p)}));
    }
    json!({
        "issuedInvoices": count_cmp(current.invoices, previous.invoices),
        "commercialOffers": count_cmp(current.offers, previous.offers),
        "requests": count_cmp(current.requests, previous.requests),
        "organizations": count_cmp(current.organizations.len() as i64, previous.organizations.len() as i64),
        "issuedInvoiceTotalsByCurrency": Value::Object(currencies),
        "isRevenue": false,
    })
}

fn build_distributions(facts: &[&AnalyticsFact], top_limit: usize, primary_currency: Option<&str>) -> (Vec<Value>, Vec<Value>) {
    #[derive(Default)]
    struct ManagerAgg { name: String, invoices: i64, offers: i64, requests: i64, totals: BTreeMap<String, i64>, organizations: BTreeSet<i64> }
    #[derive(Default)]
    struct OrgAgg { id: i64, name: Option<String>, inn: Option<String>, invoices: i64, offers: i64, requests: i64, contracts: i64, specifications: i64, totals: BTreeMap<String, i64>, last_date: i64, managers: BTreeSet<String> }
    let mut managers: BTreeMap<i64, ManagerAgg> = BTreeMap::new();
    let mut orgs: BTreeMap<i64, OrgAgg> = BTreeMap::new();
    for fact in facts {
        let manager_key = fact.manager_id.unwrap_or(0);
        let manager = managers.entry(manager_key).or_insert_with(|| ManagerAgg { name: fact.manager_name.clone().unwrap_or_else(|| "Без менеджера".into()), ..Default::default() });
        if fact.is_invoice && !fact.invoice_factura {
            manager.invoices += 1;
            *manager.totals.entry(fact.currency.clone()).or_insert(0) += fact.total_minor;
        }
        match fact.document_type.as_str() { "commercial_offer" => manager.offers += 1, "request" => manager.requests += 1, _ => {} }
        if let Some(org) = fact.organization_id { manager.organizations.insert(org); }
        let Some(org_key) = fact.organization_id else { continue; };
        let org = orgs.entry(org_key).or_insert_with(|| OrgAgg { id: org_key, name: fact.organization_name.clone(), inn: fact.organization_inn.clone(), ..Default::default() });
        if org.name.is_none() { org.name = fact.organization_name.clone(); }
        if fact.is_invoice && !fact.invoice_factura {
            org.invoices += 1;
            *org.totals.entry(fact.currency.clone()).or_insert(0) += fact.total_minor;
        }
        match fact.document_type.as_str() { "commercial_offer" => org.offers += 1, "request" => org.requests += 1, "contract" => org.contracts += 1, "specification" => org.specifications += 1, _ => {} }
        if fact.date > org.last_date { org.last_date = fact.date; }
        if let Some(name) = &fact.manager_name { org.managers.insert(name.clone()); }
    }
    let mut manager_rows: Vec<Value> = managers.into_iter().map(|(id, m)| json!({
        "managerId": if id == 0 { Value::Null } else { json!(id) },
        "managerName": m.name, "invoiceCount": m.invoices, "invoiceTotalsByCurrency": m.totals,
        "commercialOffers": m.offers, "requests": m.requests, "organizationsCount": m.organizations.len(),
    })).collect();
    manager_rows.sort_by(|a, b| b["invoiceCount"].as_i64().unwrap_or(0).cmp(&a["invoiceCount"].as_i64().unwrap_or(0)));
    let mut org_rows: Vec<OrgAgg> = orgs.into_values().collect();
    org_rows.sort_by(|a, b| {
        let sort_a = if let Some(currency) = primary_currency { *a.totals.get(currency).unwrap_or(&0) } else { 0 };
        let sort_b = if let Some(currency) = primary_currency { *b.totals.get(currency).unwrap_or(&0) } else { 0 };
        sort_b.cmp(&sort_a).then_with(|| b.invoices.cmp(&a.invoices)).then_with(|| (b.offers + b.requests).cmp(&(a.offers + a.requests))).then_with(|| a.id.cmp(&b.id))
    });
    let top: Vec<Value> = org_rows.into_iter().take(top_limit).map(|o| json!({
        "organizationId": if o.id == 0 { Value::Null } else { json!(o.id) },
        "organizationName": o.name, "inn": o.inn, "invoiceCount": o.invoices,
        "invoiceTotalsByCurrency": o.totals, "commercialOffers": o.offers, "requests": o.requests,
        "contracts": o.contracts, "specifications": o.specifications,
        "lastActivityDate": if o.last_date > 0 { json!(date_from_unix_utc(o.last_date)) } else { Value::Null },
        "managers": o.managers,
    })).collect();
    (manager_rows, top)
}

fn fact_summary(fact: &AnalyticsFact) -> Value {
    let mut out = fact.value.clone();
    if let Some(obj) = out.as_object_mut() {
        obj.remove("fields");
        obj.remove("items");
        obj.remove("versions");
        obj.insert("reference".into(), json!(fact.reference));
        obj.insert("organizationId".into(), json!(fact.organization_id));
        obj.insert("organizationName".into(), json!(fact.organization_name));
        obj.insert("organizationInn".into(), json!(fact.organization_inn));
        obj.insert("managerId".into(), json!(fact.manager_id));
        obj.insert("managerName".into(), json!(fact.manager_name));
    }
    out
}

// Build the saved associations on the same unfiltered canonical input as
// analytics. This runs only in the existing idle document worker.
pub(super) fn refresh_proposal_projection(db: &mut Connection) -> Result<bool, String> {
    if super::mail_sync::background_yield() || !super::commercial_memory::proposal_refresh_needed(db)? {return Ok(false);}
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Deferred).map_err(|e|e.to_string())?;
    if !super::commercial_memory::proposal_refresh_needed(&tx)? {return Ok(false);}
    let (invoices, invoice_review)=canonical_invoices(&tx)?;
    let (sales, sales_review)=canonical_sales(&tx)?;
    let (facts,_)=enrich_facts(&tx,invoices,invoice_review,sales,sales_review)?;
    if super::mail_sync::background_yield(){return Ok(false);}
    let inputs:Vec<&Value>=facts.iter().filter(|f|f.included).map(|f|&f.value).collect();
    let links=super::control::proposal_request_links(&tx,&inputs)?;
    super::commercial_memory::save_proposal_links(&tx,&links)?;
    tx.commit().map_err(|e|e.to_string())?;
    Ok(true)
}

// Recommendations describe observed requests, not purchases or lost sales.
// One observation per organization/day for cadence; one per organization,
// message and exact product identity for demand. Never infer a product from
// an unstructured subject line.
// Compare complete UTC-day windows with identical weekday composition.
// Counts are unique source messages, not quantities, invoices or revenue.
fn demand_insights(facts:&[AnalyticsFact],scope:&[i64],now:i64)->Value{
    const DAY:i64=86400;
    let end=now.div_euclid(DAY)*DAY;
    let starts=[end-28*DAY,end-56*DAY,end-392*DAY];
    let ends=[end,end-28*DAY,end-364*DAY];
    let mut messages:[BTreeSet<(i64,String)>;3]=std::array::from_fn(|_|BTreeSet::new());
    let mut organizations:BTreeMap<i64,(&AnalyticsFact,BTreeSet<String>)>=BTreeMap::new();
    let mut products:BTreeMap<super::equipment::ProductVariant,(String,[BTreeMap<(i64,String),(i64,String)>;3])>=BTreeMap::new();
    let mut earliest=end;
    let mut latest=0;
    for fact in facts{
        if !fact.included||fact.document_type!="request"||fact.value["direction"]!="incoming"||fact.date<end-730*DAY||fact.date>=end||!fact.manager_id.is_some_and(|id|scope.contains(&id)){continue;}
        let Some(org)=fact.organization_id else{continue;};
        let Some(sources)=fact.value["sourceMessages"].as_array()else{continue;};
        if sources.len()!=1{continue;}
        let Some(source)=sources[0].as_str().filter(|v|!v.is_empty())else{continue;};
        earliest=earliest.min(fact.date);latest=latest.max(fact.date);
        let Some(w)=(0..3).find(|&i|fact.date>=starts[i]&&fact.date<ends[i])else{continue;};
        messages[w].insert((org,source.to_string()));
        if w==0{
            let entry=organizations.entry(org).or_insert_with(||(fact,BTreeSet::new()));
            entry.1.insert(source.to_string());
            if fact.date>entry.0.date{entry.0=fact;}
        }
        for item in fact.value["items"].as_array().into_iter().flatten(){
            let Some(name)=item["name"].as_str().map(str::trim).filter(|v|!v.is_empty()&&v.chars().count()<=180)else{continue;};
            let article=item["article"].as_str().unwrap_or("").trim().to_lowercase();
            let manufacturer=item["manufacturer"].as_str().unwrap_or("").trim().to_lowercase();
            let entry=products.entry(super::equipment::product_variant(name,&article,&manufacturer,item["rawDescription"].as_str().unwrap_or(""),&item["attributes"])).or_insert_with(||(name.to_string(),std::array::from_fn(|_|BTreeMap::new())));
            entry.1[w].entry((org,source.to_string())).or_insert((fact.date,fact.reference.clone()));
        }
    }
    // Evidence of observed history is not proof of complete import coverage.
    // Avoid interpreting absent historical observations as zero demand.
    let comparable=earliest<=starts[1]&&messages[0].len()>=5&&messages[1].len()>=5;
    let seasonal=earliest<=starts[2]&&messages[0].len()>=5&&messages[2].len()>=5;
    let mut changes=Vec::new();
    let mut assortment=[0usize;3];
    let mut newly_observed=0usize;let mut no_recent=0usize;
    for ((_,article,manufacturer,_,_),(name,windows)) in products{
        let counts=windows.each_ref().map(|w|w.len());
        for i in 0..3{if counts[i]>0{assortment[i]+=1;}}
        if comparable&&counts[0]>0&&counts[1]==0{newly_observed+=1;}
        if comparable&&counts[0]==0&&counts[1]>0{no_recent+=1;}
        if !comparable||counts[0].max(counts[1])<3||counts[0].abs_diff(counts[1])<2{continue;}
        let signal=if counts[0]==0{"not_observed"}else if counts[1]==0{"newly_observed"}else if counts[0]*2>=counts[1]*3{"increase"}else if counts[1]*2>=counts[0]*3{"decrease"}else{continue;};
        let mut sources=Vec::new();
        // Preserve evidence from both comparison windows.
        for (i,w) in windows.iter().enumerate().take(if seasonal{3}else{2}){
            let mut rows:Vec<_>=w.values().collect();rows.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1.cmp(&b.1)));
            for (date,reference) in rows.into_iter().take(2){sources.push(json!({"reference":reference,"date":date_from_unix_utc(*date),"window":i}));}
        }
        changes.push((counts[0].abs_diff(counts[1]),json!({"name":name,"article":article,"manufacturer":manufacturer,"current":counts[0],"previous":counts[1],"yearAgo":if seasonal{Some(counts[2])}else{None},"signal":signal,"sources":sources})));
    }
    changes.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1["name"].as_str().cmp(&b.1["name"].as_str())));
    let mut buyers:Vec<_>=organizations.into_iter().map(|(org,(fact,sources))|(sources.len(),json!({"organizationId":org,"name":fact.organization_name,"requests":sources.len(),"sources":[{"reference":fact.reference,"date":date_from_unix_utc(fact.date)}]}))).collect();
    buyers.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1["organizationId"].as_i64().cmp(&b.1["organizationId"].as_i64())));
    let buyer_count=buyers.len();
    let top_three:usize=buyers.iter().take(3).map(|v|v.0).sum();
    let periods:Vec<_>=(0..3).map(|i|json!({"from":date_from_unix_utc(starts[i]),"to":date_from_unix_utc(ends[i]-DAY),"requests":messages[i].len(),"products":assortment[i]})).collect();
    json!({"periods":periods,"comparable":comparable,"seasonalComparable":seasonal,"newlyObserved":if comparable{Some(newly_observed)}else{None},"notObserved":if comparable{Some(no_recent)}else{None},"changes":changes.into_iter().take(16).map(|(_,v)|v).collect::<Vec<_>>(),"concentration":{"buyers":buyer_count,"requests":messages[0].len(),"topThreeRequests":top_three,"top":buyers.into_iter().take(5).map(|(_,v)|v).collect::<Vec<_>>()},"coverage":{"first":if earliest<end{Some(date_from_unix_utc(earliest))}else{None},"last":if latest>0{Some(date_from_unix_utc(latest))}else{None}}})
}
fn sales_opportunities(facts:&[AnalyticsFact],manager_ids:&[i64],now:i64)->Value{
    const DAY:i64=86400;
    let end=now.div_euclid(DAY)*DAY; // compare complete days only
    let recent_start=end-28*DAY;
    let previous_start=end-56*DAY;
    let history_start=end-730*DAY;
    let mut by_org:BTreeMap<i64,Vec<&AnalyticsFact>>=BTreeMap::new();
    let mut products:BTreeMap<super::equipment::ProductVariant,(String,BTreeMap<(i64,String),(i64,String)>)>=BTreeMap::new();
    let mut source_seen=BTreeSet::new();
    let mut earliest=end;
    let mut request_count=0usize;
    for fact in facts {
        if !fact.included||fact.document_type!="request"||fact.value["direction"]!="incoming"||fact.date<history_start||fact.date>=end||!fact.manager_id.is_some_and(|id|manager_ids.contains(&id)){continue;}
        let Some(org)=fact.organization_id else{continue;};
        let sources:Vec<&str>=fact.value["sourceMessages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if sources.len()!=1||sources[0].is_empty(){continue;}
        let source=sources[0];
        earliest=earliest.min(fact.date);
        if source_seen.insert((org,source)){request_count+=1;by_org.entry(org).or_default().push(fact);}
        if fact.date<previous_start{continue;}
        if let Some(items)=fact.value["items"].as_array(){
            for item in items{
                let Some(name)=item["name"].as_str().map(str::trim).filter(|v|!v.is_empty()&&v.chars().count()<=180)else{continue;};
                let article=item["article"].as_str().unwrap_or("").trim();
                // Exact article and name, including letter suffixes; do not
                // conflate models from different manufacturers.
                let maker=item["manufacturer"].as_str().unwrap_or("").trim();
                let key=super::equipment::product_variant(name,article,maker,item["rawDescription"].as_str().unwrap_or(""),&item["attributes"]);
                let entry=products.entry(key).or_insert_with(||(name.to_string(),BTreeMap::new()));
                entry.1.entry((org,source.to_string())).or_insert((fact.date,fact.reference.clone()));
            }
        }
    }
    let mut returning=Vec::new();
    for (org,rows) in by_org{
        let mut days:BTreeMap<i64,&AnalyticsFact>=BTreeMap::new();
        for row in rows{days.entry(row.date.div_euclid(DAY)).or_insert(row);}
        if days.len()<4{continue;}
        let times:Vec<i64>=days.keys().copied().collect();
        let mut gaps:Vec<i64>=times.windows(2).map(|w|w[1]-w[0]).collect();
        gaps.sort_unstable();
        let median=gaps[gaps.len()/2];
        if median<7||median>180||gaps.last().copied().unwrap_or(0)>median*3{continue;}
        let Some((&last,latest))=days.last_key_value()else{continue;};
        let elapsed=end.div_euclid(DAY)-last;
        if elapsed<median+median/2||elapsed>365{continue;}
        let sources:Vec<Value>=days.values().rev().take(5).map(|f|json!({"reference":f.reference,"date":date_from_unix_utc(f.date)})).collect();
        returning.push((elapsed*100/median,json!({"organizationId":org,"organizationName":latest.organization_name,"managerName":latest.manager_name,"lastDate":date_from_unix_utc(latest.date),"intervalDays":median,"elapsedDays":elapsed,"observations":days.len(),"sources":sources})));
    }
    returning.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1["organizationId"].as_i64().cmp(&b.1["organizationId"].as_i64())));
    let mut demand=Vec::new();
    // Require observable history spanning both comparison windows.
    if earliest<=previous_start{
        for ((_,article,maker,_,_),(name,events)) in products{
            let current=events.values().filter(|(date,_)|*date>=recent_start).count();
            let previous=events.len()-current;
            if current<3||previous<2||current<previous+2||current*2<previous*3{continue;}
            let buyers:BTreeSet<i64>=events.iter().filter(|(_, (date,_))|*date>=recent_start).map(|((org,_),_)|*org).collect();
            if buyers.len()<2{continue;}
            let mut evidence:Vec<_>=events.values().collect();evidence.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1.cmp(&b.1)));
            let sources:Vec<Value>=evidence.iter().take(5).map(|(date,reference)|json!({"reference":reference,"date":date_from_unix_utc(*date)})).collect();
            demand.push((current-previous,json!({"name":name,"article":article,"manufacturer":maker,"current":current,"previous":previous,"buyers":buyers.len(),"sources":sources})));
        }
    }
    demand.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1["name"].as_str().cmp(&b.1["name"].as_str())));
    json!({"insights":demand_insights(facts,manager_ids,now),"generatedAt":now,"requestCount":request_count,"returning":returning.into_iter().take(12).map(|(_,v)|v).collect::<Vec<_>>(),"demand":demand.into_iter().take(12).map(|(_,v)|v).collect::<Vec<_>>(),"period":{"from":date_from_unix_utc(recent_start),"to":date_from_unix_utc(end-DAY),"previousFrom":date_from_unix_utc(previous_start),"previousTo":date_from_unix_utc(recent_start-DAY)},"limitations":["Только подтверждённые входящие запросы в выбранной рабочей области; неполный архив может искажать результат.","Интервал обращений не равен циклу закупок. Изменение числа запросов не равно изменению продаж.","Сезонность не учтена; сравниваются два полных периода по 28 дней."]})
}

const SALES_DIGEST_KEY:&str="sales-opportunities-digest-v1";
const SALES_DIGEST_VERSION:i64=3;
const SALES_DIGEST_INTERVAL:i64=14*86400;
// Bound background rebuilds even when unrelated mail keeps changing the
// shared control revision. Explicit foreground requests remain immediate.
const SALES_BACKGROUND_MIN_INTERVAL:i64=120;
static SALES_BACKGROUND_ATTEMPT:std::sync::Mutex<Option<std::time::Instant>>=std::sync::Mutex::new(None);
static SALES_DIGEST_BUILD:std::sync::Mutex<()>=std::sync::Mutex::new(());
fn background_digest_due(last:Option<std::time::Instant>,now:std::time::Instant)->bool{
    last.is_none_or(|previous|now.saturating_duration_since(previous)>=std::time::Duration::from_secs(SALES_BACKGROUND_MIN_INTERVAL as u64))
}
fn sales_now()->i64{std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_secs() as i64).unwrap_or(0)}
fn sales_scope(db:&Connection)->Result<Vec<i64>,String>{
    let raw:Option<String>=db.query_row("SELECT payload FROM settings WHERE key='commercial-work-manager-ids'",[],|row|row.get(0)).optional().map_err(|e|e.to_string())?;
    let ids:Vec<i64>=raw.as_deref().and_then(|v|serde_json::from_str(v).ok()).unwrap_or_default();
    let mut active=Vec::new();
    for id in ids.into_iter().filter(|id|*id>0).collect::<BTreeSet<_>>(){
        if db.query_row("SELECT EXISTS(SELECT 1 FROM crm_managers WHERE id=?1 AND active=1)",[id],|row|row.get::<_,bool>(0)).map_err(|e|e.to_string())?{active.push(id);}
    }
    Ok(active)
}
fn sales_digest(db:&Connection,scope:&[i64],now:i64)->Result<Option<Value>,String>{
    let raw:Option<String>=db.query_row("SELECT payload FROM settings WHERE key=?1",[SALES_DIGEST_KEY],|row|row.get(0)).optional().map_err(|e|e.to_string())?;
    let Some(value)=raw.as_deref().and_then(|v|serde_json::from_str::<Value>(v).ok())else{return Ok(None);};
    let generated=value["result"]["generatedAt"].as_i64().unwrap_or(0);
    // Invalidate immediately on changed source or ownership. Do not display
    // old customer names to a newly configured manager.
    if value["version"]!=json!(SALES_DIGEST_VERSION)||value["scope"]!=json!(scope)||value["revision"]!=json!(super::commercial_memory::control_revision(db)?)||generated<=0||generated>now||now-generated>=SALES_DIGEST_INTERVAL{return Ok(None);}
    Ok(value.get("result").cloned())
}
fn sales_facts(db:&Connection)->Result<Vec<AnalyticsFact>,String>{
    let (sales,review)=canonical_sales(db)?;
    let (facts,_)=enrich_facts(db,vec![],vec![],sales,review)?;
    Ok(facts)
}
// Cache is optional. Never upgrade a long read snapshot to a writer.
fn save_sales_digest(db:&Connection,scope:&[i64],revision:&str,result:&Value)->Result<bool,String>{
    let payload=json!({"version":SALES_DIGEST_VERSION,"scope":scope,"revision":revision,"result":result}).to_string();
    if payload.len()>256*1024{return Ok(false);}
    let tx=rusqlite::Transaction::new_unchecked(db,rusqlite::TransactionBehavior::Immediate).map_err(|e|e.to_string())?;
    if sales_scope(&tx)?!=scope||super::commercial_memory::control_revision(&tx)?!=revision{return Ok(false);}
    tx.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,?2)",rusqlite::params![SALES_DIGEST_KEY,payload]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e|e.to_string())?;
    Ok(true)
}
pub(super) fn refresh_sales_digest(db:&mut Connection)->Result<bool,String>{
    if super::mail_sync::background_yield(){return Ok(false);}
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Deferred).map_err(|e|e.to_string())?;
    let scope=sales_scope(&tx)?;
    let now=sales_now();
    if scope.is_empty(){return Ok(false);}
    // Use the same freshness predicate in background and foreground.
    // Canonical document facts are incrementally cached; only invalidated
    // facts need extraction when the summary is rebuilt.
    if sales_digest(&tx,&scope,now)?.is_some(){return Ok(false);}
    let Ok(_build)=SALES_DIGEST_BUILD.try_lock() else{return Ok(false);};
    {
        let mut attempt=SALES_BACKGROUND_ATTEMPT.lock().map_err(|e|e.to_string())?;
        let instant=std::time::Instant::now();
        if !background_digest_due(*attempt,instant){return Ok(false);}
        *attempt=Some(instant);
    }
    let facts=sales_facts(&tx)?;
    if super::mail_sync::background_yield(){return Ok(false);}
    let revision=super::commercial_memory::control_revision(&tx)?;
    tx.commit().map_err(|e|e.to_string())?;
    let result=sales_opportunities(&facts,&scope,now);
    if super::mail_sync::background_yield(){return Ok(false);}
    save_sales_digest(db,&scope,&revision,&result)
}
#[tauri::command(async)]
pub(super) fn commercial_sales_opportunities(manager_ids:Vec<i64>,force:Option<bool>,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let allowed=sales_scope(&tx)?;
    let selected:Vec<i64>=manager_ids.into_iter().filter(|id|allowed.contains(id)).collect::<BTreeSet<_>>().into_iter().collect();
    let now=sales_now();
    if selected.is_empty(){return Ok(sales_opportunities(&[],&[],now));}
    if !force.unwrap_or(false){if let Some(mut result)=sales_digest(&tx,&selected,now)?{result["cached"]=json!(true);return Ok(result);}}
    // Do not hold a SQLite snapshot while waiting for another calculation.
    tx.commit().map_err(|e|e.to_string())?;
    let _build=SALES_DIGEST_BUILD.lock().map_err(|e|e.to_string())?;
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    if sales_scope(&tx)?!=allowed{return Err("Рабочая область изменилась. Обновите подборку.".into());}
    let now=sales_now();
    if !force.unwrap_or(false){if let Some(mut result)=sales_digest(&tx,&selected,now)?{result["cached"]=json!(true);return Ok(result);}}
    let facts=sales_facts(&tx)?;
    let revision=super::commercial_memory::control_revision(&tx)?;
    tx.commit().map_err(|e|e.to_string())?;
    let mut result=sales_opportunities(&facts,&selected,now);
    result["cached"]=json!(false);
    // Never lose a valid calculated result because optional cache persistence failed.
    if selected==allowed{result["cacheSaved"]=json!(save_sales_digest(&db,&selected,&revision,&result).unwrap_or(false));}
    if sales_scope(&db)?!=allowed||super::commercial_memory::control_revision(&db)?!=revision{return Err("Данные или рабочая область изменились. Обновите подборку.".into());}
    Ok(result)
}
#[tauri::command(async)]
pub(super) fn commercial_sales_strategy(manager_ids:Vec<i64>,force:Option<bool>,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let allowed=sales_scope(&tx)?;
    let scope:Vec<_>=manager_ids.into_iter().filter(|id|allowed.contains(id)).collect::<BTreeSet<_>>().into_iter().collect();
    if scope.is_empty(){return Err("Рабочая область не настроена".into());}
    let now=sales_now();
    let digest=match sales_digest(&tx,&scope,now)?{Some(value)=>value,None=>sales_opportunities(&sales_facts(&tx)?,&scope,now)};
    let mut signals=Vec::new();let mut local=BTreeMap::new();
    for (i,row) in digest["returning"].as_array().into_iter().flatten().take(8).enumerate(){
        let id=format!("r{}",i+1);
        signals.push(json!({"id":id,"kind":"returning","intervalDays":row["intervalDays"],"elapsedDays":row["elapsedDays"],"observations":row["observations"]}));
        local.insert(id,json!({"title":row["organizationName"],"sources":row["sources"]}));
    }
    for (i,row) in digest["demand"].as_array().into_iter().flatten().take(8).enumerate(){
        let id=format!("d{}",i+1);
        signals.push(json!({"id":id,"kind":"demand","current":row["current"],"previous":row["previous"],"buyers":row["buyers"]}));
        local.insert(id,json!({"title":row["name"],"sources":row["sources"]}));
    }
    let revision=super::commercial_memory::control_revision(&tx)?;
    tx.commit().map_err(|e|e.to_string())?;
    let mut response=super::ai::sales_strategy_with_transport(&db,&super::ai::CurlTransport,None,&json!(signals),force.unwrap_or(false))?;
    if sales_scope(&db)?!=allowed||super::commercial_memory::control_revision(&db)?!=revision{return Err("Данные изменились во время анализа. Обновите подборку.".into());}
    if let Some(actions)=response["actions"].as_array_mut(){for action in actions{if let Some(source)=action["id"].as_str().and_then(|id|local.get(id)){action["title"]=source["title"].clone();action["sources"]=source["sources"].clone();}}}
    Ok(response)
}
fn sales_regions(db:&Connection)->Result<Vec<String>,String>{
    let scope=sales_scope(db)?;
    let mut stmt=db.prepare("SELECT region,manager_id FROM crm_assignment_rules WHERE enabled=1 AND kind='territory' AND region IS NOT NULL AND trim(region)<>''").map_err(|e|e.to_string())?;
    let rows=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).map_err(|e|e.to_string())?;
    let mut regions:BTreeMap<String,BTreeSet<i64>>=BTreeMap::new();
    for row in rows{let (region,id)=row.map_err(|e|e.to_string())?;regions.entry(region).or_default().insert(id);}
    Ok(regions.into_iter().filter(|(_,ids)|ids.len()==1&&ids.iter().all(|id|scope.contains(id))).map(|(region,_)|region).collect())
}
#[tauri::command(async)]
pub(super) fn commercial_public_regions(app_handle:tauri::AppHandle)->Result<Vec<String>,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    sales_regions(&db)
}
#[tauri::command(async)]
pub(super) fn commercial_public_search(kind:String,query:String,region:String,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    if !matches!(kind.as_str(),"clients"|"tenders")||query.trim().is_empty()||query.chars().count()>180||query.contains('@')||query.contains('\n')||query.contains('\r'){return Err("Укажите только публичное название оборудования (до 180 символов)".into());}
    if !sales_regions(&db)?.contains(&region){return Err("Регион не закреплён однозначно за вашей рабочей областью".into());}
    // Only public user-entered product and territory; no archive or CRM payload.
    let response=super::ai::sales_public_search_with_transport(&db,&super::ai::CurlTransport,&json!({"kind":kind,"equipment":query.trim(),"region":region,"asOf":date_from_unix_utc(sales_now())}))?;
    if !sales_regions(&db)?.contains(&region){return Err("Рабочая область изменилась".into());}
    let parsed=super::ai::parse_json_content(response["content"].as_str().unwrap_or("")).ok_or("Некорректный результат поиска")?;
    let urls:BTreeSet<&str>=response["annotations"].as_array().into_iter().flatten().filter_map(|row|row["url"].as_str()).collect();
    let mut seen=BTreeSet::new();let mut result=Vec::new();
    for row in parsed["candidates"].as_array().into_iter().flatten(){
        let Some(url)=row["sourceUrl"].as_str().filter(|url|urls.contains(url))else{continue;};
        let Some(name)=row["name"].as_str().map(str::trim).filter(|v|!v.is_empty())else{continue;};
        if row["region"].as_str().map(str::trim)!=Some(region.as_str()){continue;}
        let inn=row["inn"].as_str().filter(|s|matches!(s.len(),10|12)&&s.bytes().all(|b|b.is_ascii_digit()));
        // Existing organizations, even archived or owned by other managers,
        // are never suggested as new. Missing INN remains unverified.
        if kind=="clients"{
            if let Some(inn)=inn{if db.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE inn=?1)",[inn],|r|r.get::<_,bool>(0)).map_err(|e|e.to_string())?{continue;}}
        }
        let number=row["number"].as_str().unwrap_or("").trim();
        if kind=="tenders"&&number.is_empty(){continue;}
        let key=if kind=="clients"{inn.unwrap_or(url).to_string()}else{number.to_lowercase()};
        if !seen.insert(key){continue;}
        let text=|key:&str|row[key].as_str().map(|s|s.chars().take(500).collect::<String>());
        let deadline=row["deadline"].as_str().and_then(date_to_unix_utc);
        if kind=="tenders"&&deadline.is_some_and(|d|d+86399<sales_now()){continue;}
        result.push(json!({"name":name.chars().take(180).collect::<String>(),"inn":inn,"region":region,"sourceUrl":url,"evidence":text("evidence"),"sourceDate":text("sourceDate"),"number":text("number"),"deadline":text("deadline"),"payment":text("payment"),"delivery":text("delivery"),"requirements":text("requirements"),"uncertainty":text("uncertainty"),"identityChecked":false}));
        if result.len()==5{break;}
    }
    Ok(json!({"candidates":result,"cached":response["cached"],"model":response["model"],"checkedAt":sales_now(),"limitations":["Сведения извлечены AI из открытых источников, не проверены независимо. Регион и ИНН требуют проверки по оригиналу.","Контакты, действительность тендера, условия и пригодность оборудования не подтверждены."]}))
}

fn product_buyers(facts:&[AnalyticsFact],scope:&[i64],query:&str,now:i64,aliases:&BTreeMap<String,String>,matched_groups:&BTreeSet<String>)->Value{
    let q=super::equipment::product_identity(query,"","").0;
    if q.is_empty()||q.chars().count()>180{return json!({"products":[]});}
    let mut products:BTreeMap<super::equipment::ProductVariant,(String,BTreeMap<i64,(&AnalyticsFact,BTreeSet<String>)>)>=BTreeMap::new();
    for fact in facts{
        if !fact.included||fact.document_type!="request"||fact.value["direction"]!="incoming"||fact.date<now-730*86400||fact.date>now||!fact.manager_id.is_some_and(|id|scope.contains(&id)){continue;}
        let Some(org)=fact.organization_id else{continue;};
        let Some(sources)=fact.value["sourceMessages"].as_array()else{continue;};
        if sources.len()!=1{continue;}
        let Some(source)=sources[0].as_str().filter(|s|!s.is_empty())else{continue;};
        for item in fact.value["items"].as_array().into_iter().flatten(){
            let Some(name)=item["name"].as_str().map(str::trim).filter(|s|!s.is_empty()&&s.chars().count()<=180)else{continue;};
            let article=item["article"].as_str().unwrap_or("").trim().to_lowercase();
            let maker=item["manufacturer"].as_str().unwrap_or("").trim().to_lowercase();
            let key=super::equipment::product_variant(name,&article,&maker,item["rawDescription"].as_str().unwrap_or(""),&item["attributes"]);
            let alias=super::equipment::observation_alias(&fact.value,item,aliases);
            if !super::equipment::product_query_matches(&q,name,&article,&maker,alias)
                && !super::equipment::matches_manual_group(alias,matched_groups){continue;}
            let entry=products.entry(key).or_insert_with(||(name.to_string(),BTreeMap::new()));
            let buyer=entry.1.entry(org).or_insert_with(||(fact,BTreeSet::new()));
            buyer.1.insert(source.to_string());
            if fact.date>buyer.0.date{buyer.0=fact;}
        }
    }
    let total=products.len();
    let mut groups:Vec<Value>=products.into_iter().map(|((_,article,maker,_,_),(name,buyers))|{
        let count=buyers.len();
        let mut rows:Vec<_>=buyers.into_iter().map(|(org,(fact,sources))|json!({"organizationId":org,"organizationName":fact.organization_name,"managerName":fact.manager_name,"lastDate":date_from_unix_utc(fact.date),"dateUtc":fact.date,"requests":sources.len(),"reference":fact.reference})).collect();
        rows.sort_by(|a,b|b["requests"].as_u64().cmp(&a["requests"].as_u64()).then_with(||b["dateUtc"].as_i64().cmp(&a["dateUtc"].as_i64())).then_with(||a["organizationId"].as_i64().cmp(&b["organizationId"].as_i64())));
        rows.truncate(20);
        json!({"name":name,"article":article,"manufacturer":maker,"buyerCount":count,"buyers":rows})
    }).collect();
    groups.sort_by(|a,b|b["buyerCount"].as_u64().cmp(&a["buyerCount"].as_u64()).then_with(||a["name"].as_str().cmp(&b["name"].as_str())));
    groups.truncate(20);
    json!({"products":groups,"total":total,"periodDays":730})
}
#[tauri::command(async)]
pub(super) fn commercial_product_buyers(query:String,manager_ids:Vec<i64>,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let allowed=sales_scope(&tx)?;
    let scope:Vec<_>=manager_ids.into_iter().filter(|id|allowed.contains(id)).collect();
    if scope.is_empty()||query.trim().is_empty(){return Ok(json!({"products":[],"total":0,"periodDays":730}));}
    let facts=sales_facts(&tx)?;
    let aliases=super::equipment::load_aliases(&tx)?;
    let q=super::equipment::product_identity(&query,"","").0;
    let now=sales_now();
    // Discover group names only from the same authorized request scope.
    // No invoice/other-manager facts can expand this personal search.
    let matched_groups=super::equipment::matched_manual_groups(
        facts.iter().filter(|f|f.included&&f.document_type=="request"&&f.value["direction"]=="incoming"
            &&f.date>=now-730*86400&&f.date<=now&&f.manager_id.is_some_and(|id|scope.contains(&id))
            &&f.organization_id.is_some()).map(|f|&f.value),&q,&aliases);
    let result=product_buyers(&facts,&scope,&query,now,&aliases,&matched_groups);
    tx.commit().map_err(|e|e.to_string())?;
    Ok(result)
}

pub(super) fn analytics(db: &Connection, filter: &AnalyticsFilter) -> Result<Value, String> {
    // All facts, owner scope and persisted links must be from one read
    // snapshot, not mixed across concurrent mail/CRM commits.
    analytics_with_profile(db,filter,None)
}

pub(super) fn analytics_with_profile(db:&Connection,filter:&AnalyticsFilter,profile_org:Option<i64>)->Result<Value,String>{
    if db.is_autocommit() {
        let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
        let result=analytics_snapshot(&tx,filter,profile_org)?;
        tx.commit().map_err(|e|e.to_string())?;
        Ok(result)
    }else{analytics_snapshot(db,filter,profile_org)}
}

fn analytics_snapshot(db: &Connection, filter: &AnalyticsFilter, profile_org:Option<i64>) -> Result<Value, String> {
    let from_filter = match filter.date_from.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(date) => Some(date_to_unix_utc(date).ok_or_else(|| "Некорректная дата начала периода".to_string())?),
        None => None,
    };
    let to_filter = match filter.date_to.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(date) => Some(date_to_unix_utc(date).ok_or_else(|| "Некорректная дата окончания периода".to_string())? + 86_399),
        None => None,
    };
    if let (Some(from), Some(to)) = (from_filter, to_filter) {
        if from > to { return Err("Дата начала периода позже даты окончания".into()); }
    }
    let (invoices, invoice_review) = canonical_invoices(db)?;
    let (sales, sales_review) = canonical_sales(db)?;
    let (mut facts, mut review) = enrich_facts(db, invoices, invoice_review, sales, sales_review)?;
    // Incoming supplier offers and outgoing requests are not customer demand or our proposals.
    for fact in &mut facts {
        let direction = fact.value["direction"].as_str().unwrap_or("");
        let wrong_direction = match fact.document_type.as_str() { "request" => direction != "incoming", "commercial_offer" => direction != "outgoing_confirmed", _ => false };
        if fact.included && wrong_direction {
            fact.included = false;
            review.push(json!({"kind":"direction_mismatch","reference":fact.reference,"reasons":["Направление документа не соответствует коммерческому показателю"]}));
        }
    }
    let mut document_review = document_review_items(db)?;
    review.append(&mut document_review);
    let coverage_input = summarize_facts(&facts, review.len());
    let in_range = |fact: &AnalyticsFact| {
        if let Some(from) = from_filter { if fact.date < from { return false; } }
        if let Some(to) = to_filter { if fact.date > to { return false; } }
        matches_filter(fact, filter)
    };
    let filtered: Vec<&AnalyticsFact> = facts.iter().filter(|fact| in_range(fact)).collect();
    let included: Vec<&AnalyticsFact> = filtered.iter().copied().filter(|fact| fact.included).collect();
    // Receipt dates are independent of invoice issue dates. Resolve against
    // all invoice candidates before applying owner/account/document filters.
    let payment_facts:Vec<&Value>=facts.iter().filter(|f|f.is_invoice).map(|f|&f.value).collect();
    let payment_scope:BTreeSet<&str>=facts.iter().filter(|f|f.is_invoice && f.included && !f.invoice_factura && matches_filter(f,filter)).map(|f|f.reference.as_str()).collect();
    let payment_from=from_filter.map(date_from_unix_utc);
    let payment_to=to_filter.map(date_from_unix_utc);
    let receipts=if profile_org.is_none(){
        super::payments::linked_receipts(db,&payment_facts,&payment_scope,payment_from.as_deref(),payment_to.as_deref()).unwrap_or_else(|error|json!({"error":error}))
    }else{Value::Null};
    let payment_summary=profile_org.map(|org|super::payments::organization_payment_summary(db,org,&payment_facts).unwrap_or_else(|error|json!({"error":error})));
    let mut current_metrics = RangeMetrics::default();
    for fact in &included { current_metrics.add(fact); }
    let new_organizations: Option<usize> = from_filter.map(|from| {
        let mut earliest: BTreeMap<i64, i64> = BTreeMap::new();
        for fact in facts.iter().filter(|fact| fact.included && matches_filter(fact, filter)) {
            if let Some(org) = fact.organization_id {
                let entry = earliest.entry(org).or_insert(fact.date);
                if fact.date > 0 && (*entry == 0 || fact.date < *entry) { *entry = fact.date; }
            }
        }
        current_metrics.organizations.iter().filter(|org| earliest.get(org).map(|first| *first >= from).unwrap_or(false)).count()
    });
    let (comparison, previous_period) = if let (Some(from), Some(to)) = (from_filter, to_filter) {
        let span = to - from + 1;
        let prev_from = from - span;
        let prev_to = from - 1;
        let mut previous_metrics = RangeMetrics::default();
        for fact in facts.iter().filter(|fact| fact.included && matches_filter(fact, filter) && fact.date >= prev_from && fact.date <= prev_to) {
            previous_metrics.add(fact);
        }
        (Some(build_comparison(&current_metrics, &previous_metrics)), Some(json!({"from": date_from_unix_utc(prev_from), "to": date_from_unix_utc(prev_to)})))
    } else { (None, None) };
    let dynamics_range = match (from_filter, to_filter) {
        (Some(from), Some(to)) => Some((from, to)),
        _ => {
            let dates: Vec<i64> = included.iter().map(|f| f.date).filter(|d| *d > 0).collect();
            match (dates.iter().min().copied(), dates.iter().max().copied()) {
                (Some(min), Some(max)) => Some((min, max)),
                _ => None,
            }
        }
    };
    let dynamics = match dynamics_range {
        Some((from, to)) => build_dynamics(&included, from, to),
        None => json!([]),
    };
    let (manager_rows, top_organizations) = build_distributions(&included, usize::MAX, filter.currency.as_deref());
    // Resolve links using the entire eligible read model, before period or
    // manager filters. Export only relations with both ends in the requested
    // scope; an excluded rival request must still prevent a false match.
    let link_inputs: Vec<&Value> = facts.iter().filter(|fact| fact.included).map(|fact| &fact.value).collect();
    let visible_refs: BTreeSet<&str> = included.iter().map(|fact| fact.reference.as_str()).collect();
    let unfiltered_links=match super::commercial_memory::saved_proposal_links(db)? {
        Some(links)=>links,
        None=>crate::control::proposal_request_links(db, &link_inputs)?,
    };
    let proposal_links: Vec<Value> = unfiltered_links.into_iter().filter(|link| {
            link["requestReference"].as_str().is_some_and(|r| visible_refs.contains(r))
                && link["proposalReference"].as_str().is_some_and(|r| visible_refs.contains(r))
        }).collect();
    let mut links_by_request: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    let mut links_by_proposal: BTreeMap<&str, &Value> = BTreeMap::new();
    for link in &proposal_links {
        if let (Some(request), Some(proposal)) = (link["requestReference"].as_str(), link["proposalReference"].as_str()) {
            links_by_request.entry(request).or_default().push(link);
            links_by_proposal.insert(proposal, link);
        }
    }
    let mut fact_rows: Vec<Value> = included.iter().map(|fact| {
        let mut row = fact_summary(fact);
        if let Some(links) = links_by_request.get(fact.reference.as_str()) {
            row["linkedProposals"] = json!(links);
        }
        if let Some(link) = links_by_proposal.get(fact.reference.as_str()) {
            row["linkedRequest"] = (*link).clone();
        }
        row
    }).collect();
    fact_rows.sort_by(|a, b| b["dateUtc"].as_i64().unwrap_or(0).cmp(&a["dateUtc"].as_i64().unwrap_or(0)));
    let facts_total = fact_rows.len();
    fact_rows.truncate(2000);
    let review_total = review.len();
    review.truncate(100);
    let (_orgs, _by_inn, organization_options) = load_org_catalog(db);
    let mut managers_options = Vec::new();
    if let Ok(mut stmt) = db.prepare("SELECT id,name,active FROM crm_managers ORDER BY name,id") {
        if let Ok(rows) = stmt.query_map([], |r| Ok(json!({"id": r.get::<_,i64>(0)?, "name": r.get::<_,String>(1)?, "active": r.get::<_,bool>(2)?}))) {
            for row in rows.flatten() { managers_options.push(row); }
        }
    }
    let account_keys: BTreeSet<String> = facts.iter().flat_map(|f| f.account_keys.iter().cloned()).collect();
    let mut currencies: BTreeSet<String> = current_metrics.invoice_by_currency.keys().cloned().collect();
    currencies.extend(facts.iter().filter(|f| f.is_invoice && f.currency != "UNKNOWN").map(|f| f.currency.clone()));
    let document_types: BTreeSet<String> = facts.iter().map(|f| f.document_type.clone()).collect();
    let excluded_facts = filtered.len().saturating_sub(included.len());
    let quality = json!({
        "includedFacts": included.len(),
        "excludedFacts": excluded_facts,
        "undatedFacts": included.iter().filter(|f| f.date == 0).count(),
        "reviewQueueCount": review_total,
        "reviewQueue": review,
        "coverage": coverage_with(db, Some(&coverage_input))?,
        "note": "Суммы выставленных счетов — не выручка; валюты не смешиваются; версии и копии не суммируются.",
    });
    let mut metrics_json = current_metrics.json();
    if let Some(obj) = metrics_json.as_object_mut() {
        obj.insert("newOrganizationsCount".into(), json!(new_organizations));
        // These are observed links, not a conversion or fulfillment rate.
        obj.insert("requestsWithLinkedProposal".into(), json!(links_by_request.len()));
        obj.insert("linkedProposalCount".into(), json!(links_by_proposal.len()));
    }
    Ok(json!({
        "filter": filter,
        "resolvedPeriod": {
            "from": from_filter.map(date_from_unix_utc),
            "to": to_filter.map(date_from_unix_utc),
        },
        "metrics": metrics_json,
        "receipts": receipts,
        "paymentSummary": payment_summary,
        "comparison": comparison,
        "previousPeriod": previous_period,
        "dynamics": dynamics,
        "dynamicsGranularity": dynamics_range.map(|(from, to)| {
            let days = ((to - from).div_euclid(86_400)) + 1;
            if days <= 45 { "day" } else if days <= 180 { "week" } else { "month" }
        }),
        "byManager": manager_rows,
        "topOrganizations": top_organizations,
        "facts": fact_rows,
        "factsTotal": facts_total,
        "proposalLinkNote": "Только подтверждённые связи заявки и исходящего предложения в выбранной выборке; не показатель выполнения, оплаты или продаж.",
        "unlinkedFacts": included.iter().filter(|f| f.organization_id.is_none()).count(),
        "quality": quality,
        "filterOptions": {
            "accounts": account_keys,
            "managers": managers_options,
            "organizations": organization_options,
            "documentTypes": document_types,
            "currencies": currencies,
        },
    }))
}

pub(super) fn analytics_for_ai(db: &Connection, filter: &AnalyticsFilter) -> Result<Value, String> {
    let full = analytics(db, filter)?;
    let compact = json!({
        "period": full.get("resolvedPeriod").cloned().unwrap_or(Value::Null),
        "previousPeriod": full.get("previousPeriod").cloned().unwrap_or(Value::Null),
        "filter": filter,
        "metrics": full.get("metrics").cloned().unwrap_or(Value::Null),
        "comparison": full.get("comparison").cloned().unwrap_or(Value::Null),
        "dynamics": serde_json::Value::Array(full.get("dynamics").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(60).collect()),
        "byManager": serde_json::Value::Array(full.get("byManager").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(12).collect()),
        "topOrganizations": serde_json::Value::Array(full.get("topOrganizations").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(12).collect()),
        "quality": {
            "includedFacts": full.pointer("/quality/includedFacts").cloned().unwrap_or(json!(0)),
            "excludedFacts": full.pointer("/quality/excludedFacts").cloned().unwrap_or(json!(0)),
            "reviewQueueCount": full.pointer("/quality/reviewQueueCount").cloned().unwrap_or(json!(0)),
            "note": full.pointer("/quality/note").cloned().unwrap_or(Value::Null),
        },
    });
    Ok(compact)
}

fn messages_for_reference(db: &Connection, reference: &str) -> Result<Vec<Value>, String> {
    let message_ids: Vec<String> = if let Some(rest) = reference.strip_prefix("sales_request:") {
        let request_id: i64 = rest.parse().map_err(|_| "Некорректная ссылка".to_string())?;
        let mut stmt = db.prepare("SELECT DISTINCT message_id FROM sales_request_sources WHERE request_id=?1").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([request_id], |r| r.get::<_,String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    } else if let Some(rest) = reference.strip_prefix("invoice:") {
        let invoice_id: i64 = rest.split(':').next().unwrap_or("").parse().map_err(|_| "Некорректная ссылка".to_string())?;
        let mut stmt = db.prepare("SELECT DISTINCT s.message_id FROM invoice_sources s JOIN invoice_revisions r ON r.id=s.revision_id WHERE r.invoice_id=?1").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([invoice_id], |r| r.get::<_,String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    } else if let Some(rest) = reference.strip_prefix("document:") {
        let document_id: i64 = rest.parse().map_err(|_| "Некорректная ссылка".to_string())?;
        let mut stmt = db.prepare("SELECT DISTINCT a.message_id FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=?1").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([document_id], |r| r.get::<_,String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    } else { Vec::new() };
    messages_for_ids(db, message_ids)
}

fn messages_for_ids(db: &Connection, message_ids: Vec<String>) -> Result<Vec<Value>, String> {
    let mut messages = Vec::new();
    for message_id in message_ids.into_iter().take(20) {
        let row: Option<(String, String)> = db.query_row(
            "SELECT l.account,h.payload FROM mail_locations l JOIN headers h USING(account,folder,validity,uid) WHERE l.message_id=?1 ORDER BY h.date_utc DESC LIMIT 1",
            [&message_id], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(|e| e.to_string())?;
        if let Some((account_key, payload)) = row {
            let login = account_login(&account_key).unwrap_or_default();
            if let Ok(header) = serde_json::from_str::<Value>(&payload) {
                messages.push(json!({"login": login, "header": header}));
            }
        }
    }
    Ok(messages)
}

pub(super) fn drilldown(db: &Connection, reference: &str) -> Result<Value, String> {
    // Invoice versions, allocation candidates and imported bank receipts
    // must describe the same SQLite snapshot.
    if db.is_autocommit(){
        let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
        let result=drilldown_snapshot(&tx,reference)?;
        tx.commit().map_err(|e|e.to_string())?;
        Ok(result)
    }else{drilldown_snapshot(db,reference)}
}

fn drilldown_snapshot(db: &Connection, reference: &str) -> Result<Value, String> {
    let reference = reference.trim();
    let messages = if reference.starts_with("invoice:") {
        Vec::new()
    } else {
        messages_for_reference(db, reference)?
    };
    if let Some(rest) = reference.strip_prefix("sales_request:") {
        let request_id: i64 = rest.parse().map_err(|_| "Некорректная ссылка".to_string())?;
        let row: Option<String> = db.query_row(
            "SELECT json_object('requestId',r.id,'documentId',r.document_id,'status',r.status,'customerName',r.customer_name,'externalNumber',r.external_number,'requestedDeliveryDate',r.requested_delivery_date,'kind',CASE WHEN r.document_id IS NULL AND ar.provider='local-rules' AND ar.prompt_version='mail-request-v1' AND ar.status='completed' THEN 'request' ELSE c.kind END,'classificationStatus',CASE WHEN r.document_id IS NULL AND ar.provider='local-rules' AND ar.prompt_version='mail-request-v1' AND ar.status='completed' THEN 'auto' ELSE c.status END,'requirements',json(CASE WHEN r.document_id IS NULL AND ar.provider='local-rules' AND ar.prompt_version='mail-request-v1' AND ar.status='completed' THEN coalesce(json_extract(ar.result_json,'$.requirements'),'[]') ELSE '[]' END),'reasons',json(c.reasons_json),'fields',json(c.fields_json)) FROM sales_requests r LEFT JOIN document_classifications c ON c.document_id=r.document_id LEFT JOIN analysis_runs ar ON ar.id=r.analysis_run_id WHERE r.id=?1",
            [request_id], |r| r.get(0),
        ).optional().map_err(|e| e.to_string())?;
        let Some(fact) = row else { return Err("Коммерческий документ не найден".into()); };
        let mut stmt = db.prepare("SELECT i.id,i.ordinal,i.raw_description,i.name,i.article,i.manufacturer,i.quantity,i.unit,i.attributes_json,i.confidence,(SELECT json_group_array(json_object('field',e.field,'blockId',e.block_id,'cellId',e.cell_id,'excerpt',e.excerpt)) FROM sales_item_evidence e WHERE e.item_id=i.id) FROM sales_request_items i WHERE i.request_id=?1 ORDER BY i.ordinal LIMIT 500").map_err(|e| e.to_string())?;
        let items = stmt.query_map([request_id], |r| Ok(json!({"id": r.get::<_,i64>(0)?, "ordinal": r.get::<_,i64>(1)?, "rawDescription": r.get::<_,String>(2)?, "name": r.get::<_,Option<String>>(3)?, "article": r.get::<_,Option<String>>(4)?, "manufacturer": r.get::<_,Option<String>>(5)?, "quantity": r.get::<_,Option<String>>(6)?, "unit": r.get::<_,Option<String>>(7)?, "attributes": serde_json::from_str::<Value>(&r.get::<_,String>(8)?).unwrap_or_else(|_| json!({})), "confidence": r.get::<_,Option<f64>>(9)?, "evidence": serde_json::from_str::<Value>(&r.get::<_,String>(10)?).unwrap_or_else(|_| json!([]))}))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
        let revisions: i64 = db.query_row("SELECT count(*) FROM sales_request_revisions WHERE request_id=?1", [request_id], |r| r.get(0)).unwrap_or(0);
        let mut stmt = db.prepare("SELECT d.id,a.id,a.filename,a.mime_type FROM sales_requests r JOIN documents d ON d.id=r.document_id JOIN attachments a ON a.id=d.attachment_id WHERE r.id=?1").map_err(|e| e.to_string())?;
        let docs = stmt.query_map([request_id], |r| Ok(json!({"documentId":r.get::<_,i64>(0)?,"attachmentId":r.get::<_,i64>(1)?,"filename":r.get::<_,String>(2)?,"mimeType":r.get::<_,String>(3)?}))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
        return Ok(json!({"reference": reference, "fact": serde_json::from_str::<Value>(&fact).unwrap_or(Value::Null), "items": items, "revisionCount": revisions, "messages": messages, "documents": docs, "note": "Исходные результаты и ручные правки сохранены в sales_request_revisions/sales_manual_edits"}));
    }
    if let Some(rest) = reference.strip_prefix("invoice:") {
        let mut parts = rest.split(':');
        let invoice_id: i64 = parts.next().unwrap_or("").parse().map_err(|_| "Некорректная ссылка".to_string())?;
        let number = parts.next().unwrap_or("");
        let (facts, _) = canonical_invoices(db)?;
        let Some(group) = facts.iter().find(|f| f.get("reference").and_then(|v| v.as_str()) == Some(reference)) else {
            let groups_for_invoice = facts.iter().filter(|f| f.get("invoiceId").and_then(|v| v.as_i64()) == Some(invoice_id)).count();
            if groups_for_invoice > 1 {
                return Err("Ссылка на счёт неоднозначна: у номера несколько канонических групп. Откройте счёт из аналитики заново.".into());
            }
            return Err("Счёт не найден среди канонических групп".into());
        };
        let latest_rev_id = group.get("latestRevisionId").and_then(|v| v.as_i64()).unwrap_or(0);
        let revision_ids: Vec<i64> = group.get("versions").and_then(|v| v.as_array())
            .map(|items| items.iter().filter_map(|v| v.get("revisionId").and_then(|x| x.as_i64())).collect())
            .unwrap_or_default();
        let revision_ids_json = serde_json::to_string(&revision_ids).map_err(|e| e.to_string())?;
        let mut revisions = Vec::new();
        {
            let mut stmt = db.prepare("SELECT r.id,r.invoice_date,r.currency,r.total_minor,r.vat_minor,r.content_fingerprint,r.buyer_kpp,r.supplier_kpp,r.supplier_inn,o.name,o.inn FROM invoice_revisions r JOIN organizations o ON o.id=r.buyer_id WHERE r.invoice_id=?1 AND r.id IN (SELECT value FROM json_each(?2)) ORDER BY r.invoice_date,r.id").map_err(|e| e.to_string())?;
            let rows = stmt.query_map(rusqlite::params![invoice_id, revision_ids_json], |r| Ok(json!({"revisionId": r.get::<_,i64>(0)?, "invoiceDate": r.get::<_,String>(1)?, "currency": r.get::<_,String>(2)?, "totalMinor": r.get::<_,i64>(3)?, "vatMinor": r.get::<_,Option<i64>>(4)?, "fingerprint": r.get::<_,String>(5)?, "buyerKpp": r.get::<_,Option<String>>(6)?, "supplierKpp": r.get::<_,Option<String>>(7)?, "supplierInn": r.get::<_,Option<String>>(8)?, "buyerName": r.get::<_,Option<String>>(9)?, "buyerInn": r.get::<_,String>(10)?}))).map_err(|e| e.to_string())?;
            for row in rows { revisions.push(row.map_err(|e| e.to_string())?); }
        }
        let mut items = Vec::new();
        if latest_rev_id > 0 {
            let mut stmt = db.prepare("SELECT ordinal,code,name,quantity,unit,unit_price,total_minor,vat_rate,vat_minor FROM invoice_items WHERE revision_id=?1 ORDER BY ordinal").map_err(|e| e.to_string())?;
            let rows = stmt.query_map([latest_rev_id], |r| Ok(json!({"ordinal": r.get::<_,i64>(0)?, "code": r.get::<_,Option<String>>(1)?, "name": r.get::<_,String>(2)?, "quantity": r.get::<_,String>(3)?, "unit": r.get::<_,Option<String>>(4)?, "unitPrice": r.get::<_,Option<String>>(5)?, "totalMinor": r.get::<_,i64>(6)?, "vatRate": r.get::<_,Option<String>>(7)?, "vatMinor": r.get::<_,Option<i64>>(8)?}))).map_err(|e| e.to_string())?;
            for row in rows { items.push(row.map_err(|e| e.to_string())?); }
        }
        let fact: Option<String> = db.query_row(
            "SELECT json_object('invoiceId',i.id,'number',i.number,'supplierId',i.supplier_id,'supplier',o.name,'supplierNamespace','internal_supplier_namespace','latestRevisionId',r.id,'invoiceDate',r.invoice_date,'currency',r.currency,'totalMinor',r.total_minor,'vatMinor',r.vat_minor,'buyer',b.name,'buyerInn',b.inn,'buyerKpp',r.buyer_kpp,'supplierKpp',r.supplier_kpp,'supplierInn',r.supplier_inn) FROM invoices i JOIN invoice_revisions r ON r.invoice_id=i.id AND r.id=?2 JOIN organizations o ON o.id=i.supplier_id JOIN organizations b ON b.id=r.buyer_id WHERE i.id=?1",
            rusqlite::params![invoice_id, latest_rev_id], |r| r.get(0),
        ).optional().map_err(|e| e.to_string())?;
        let mut docs = Vec::new();
        {
            let mut stmt = db.prepare("SELECT d.id,a.filename,a.mime_type,a.id FROM invoice_sources s JOIN invoice_revisions r ON r.id=s.revision_id JOIN documents d ON d.attachment_id=s.attachment_id JOIN attachments a ON a.id=s.attachment_id WHERE r.invoice_id=?1 AND r.id IN (SELECT value FROM json_each(?2)) GROUP BY d.id").map_err(|e| e.to_string())?;
            let rows = stmt.query_map(rusqlite::params![invoice_id, revision_ids_json], |r| Ok(json!({"documentId": r.get::<_,i64>(0)?, "filename": r.get::<_,String>(1)?, "mimeType": r.get::<_,String>(2)?, "attachmentId": r.get::<_,i64>(3)?}))).map_err(|e| e.to_string())?;
            for row in rows { docs.push(row.map_err(|e| e.to_string())?); }
        }
        let message_ids: Vec<String> = group.get("sourceMessages").and_then(|v| v.as_array())
            .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let messages = messages_for_ids(db, message_ids)?;
        let payment=super::payments::invoice_payment_status(db,group,&facts)?;
        return Ok(json!({"reference": reference, "payment":payment, "fact": fact.and_then(|s| serde_json::from_str::<Value>(&s).ok()), "revisions": revisions, "items": items, "messages": messages, "documents": docs, "note": format!("Номер: {number}. Показана только выбранная каноническая группа; версии не суммируются; выставленные суммы не являются выручкой.")}));
    }
    if let Some(rest) = reference.strip_prefix("document:") {
        let document_id: i64 = rest.parse().map_err(|_| "Некорректная ссылка".to_string())?;
        let doc: Option<String> = db.query_row("SELECT json_object('documentId',d.id,'attachmentId',a.id,'filename',a.filename,'mimeType',a.mime_type,'size',coalesce(length(bc.content),length(a.content)),'classificationKind',c.kind,'classificationStatus',c.status,'reasons',json(c.reasons_json),'fields',json(c.fields_json)) FROM documents d JOIN attachments a ON a.id=d.attachment_id LEFT JOIN blob_content bc ON bc.sha256=a.blob_sha256 LEFT JOIN document_classifications c ON c.document_id=d.id WHERE d.id=?1", [document_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
        let Some(fact) = doc else { return Err("Документ не найден".into()); };
        let parsed = serde_json::from_str::<Value>(&fact).unwrap_or(Value::Null);
        let docs = vec![json!({"documentId":parsed["documentId"],"attachmentId":parsed["attachmentId"],"filename":parsed["filename"],"mimeType":parsed["mimeType"]})];
        return Ok(json!({"reference": reference, "fact": parsed, "messages": messages, "documents": docs, "revisions": []}));
    }
    Err("Неизвестная ссылка drill-down".into())
}

#[tauri::command(async)]
pub(super) fn commercial_analytics(filter: Option<AnalyticsFilter>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    analytics(&db, &filter.unwrap_or_default())
}

#[tauri::command(async)]
pub(super) fn commercial_analytics_drilldown(reference: String, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    drilldown(&db, &reference)
}

#[tauri::command(async)]
pub(super) fn commercial_ai_report(filter: Option<AnalyticsFilter>, force: Option<bool>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    let filter = filter.unwrap_or_default();
    let aggregates = analytics_for_ai(&db, &filter)?;
    let report = crate::ai::commercial_report_with_transport(&db, &crate::ai::CurlTransport, None, &aggregates, force.unwrap_or(false))?;
    Ok(json!({"report": report, "aggregates": aggregates, "filter": filter}))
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

    #[test]
    fn background_digest_attempts_are_rate_limited(){
        let start=std::time::Instant::now();
        assert!(background_digest_due(None,start));
        assert!(!background_digest_due(Some(start),start+std::time::Duration::from_secs(119)));
        assert!(background_digest_due(Some(start),start+std::time::Duration::from_secs(120)));
    }
    #[test]
    fn sales_digest_is_invalidated_by_changed_ownership_and_reused_when_unchanged(){
        let db=memory();
        db.execute("INSERT INTO crm_managers(id,name,active) VALUES(777,'Manager',1)",[]).unwrap();
        db.execute("INSERT INTO organizations(id,inn,name,manager_id) VALUES(777,'7707083893','Buyer',777)",[]).unwrap();
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('commercial-work-manager-ids','[777]')",[]).unwrap();
        let now=1000*86400;
        let revision=super::super::commercial_memory::control_revision(&db).unwrap();
        let result=sales_opportunities(&[],&[777],now);
        assert!(save_sales_digest(&db,&[777],&revision,&result).unwrap());
        assert!(sales_digest(&db,&[777],now).unwrap().is_some());
        db.execute("UPDATE organizations SET manager_id=NULL WHERE id=777",[]).unwrap();
        assert!(sales_digest(&db,&[777],now).unwrap().is_none());
        assert!(!save_sales_digest(&db,&[777],&revision,&result).unwrap());
    }
    #[test]
    fn commercial_catalog_excludes_inactive_managers_without_losing_customer(){
        let db=memory();
        db.execute("INSERT INTO crm_managers(id,name,active) VALUES(777,'Inactive',0)",[]).unwrap();
        db.execute("INSERT INTO organizations(id,inn,name,manager_id) VALUES(777,'7707083893','Buyer',777)",[]).unwrap();
        let (orgs,_,_)=load_org_catalog(&db);
        assert!(orgs.contains_key(&777));
        assert_eq!(orgs[&777].manager_id,None);
        db.execute("UPDATE crm_managers SET active=1 WHERE id=777",[]).unwrap();
        assert_eq!(load_org_catalog(&db).0[&777].manager_id,Some(777));
    }
    #[test]
    fn demand_insights_deduplicates_and_keeps_scope_and_variants(){
        fn fact(id:&str,day:i64,org:i64,manager:i64,name:&str)->AnalyticsFact{
            AnalyticsFact{value:json!({"direction":"incoming","sourceMessages":[id],"items":[{"name":name}]}),reference:format!("sales_request:{id}"),is_invoice:false,invoice_factura:false,document_type:"request".into(),date:day*86400,currency:"UNKNOWN".into(),total_minor:0,organization_id:Some(org),organization_name:Some(format!("Org {org}")),organization_inn:None,manager_id:Some(manager),manager_name:None,account_keys:vec![],included:true}
        }
        let mut facts=vec![fact("a",990,1,1,"ККТ-61"),fact("a",990,1,1,"ККТ-61"),fact("other",990,2,2,"ККТ-61"),fact("b",990,1,1,"ККТ-61А"),fact("old",940,1,1,"ККТ-61")];
        for i in 0..5{facts.push(fact(&format!("p{i}"),950,1,1,"ККТ-61"));facts.push(fact(&format!("c{i}"),980,1,1,"ККТ-61А"));}
        let v=demand_insights(&facts,&[1],1000*86400);
        assert_eq!(v["periods"][0]["requests"],7);
        assert_eq!(v["periods"][0]["products"],2);
        assert_eq!(v["periods"][1]["requests"],5);
        assert_eq!(v["seasonalComparable"],false);
        assert_eq!(v["concentration"]["topThreeRequests"],7);
        assert_eq!(v["comparable"],true);
        assert!(v["changes"].as_array().unwrap().iter().any(|r|r["name"]=="ККТ-61А"&&r["signal"]=="newly_observed"));
        assert_eq!(demand_insights(&facts,&[],1000*86400)["periods"][0]["requests"],0);
    }
    fn memory() -> Connection { super::super::open_cache(std::path::Path::new(":memory:")).unwrap() }

    fn seed_base(db: &Connection, account: &str, from: &str) -> String {
        let account_key = serde_json::json!(["imap.example.test", 993, account]).to_string();
        let msg_id = format!("m-{}-{}", account, from.replace('@', "-"));
        let uid: u32 = if from == account { 1 } else { 2 };
        let raw = format!("From: {from}\r\nTo: {account}\r\nSubject: Invoice\r\n\r\nBody").into_bytes();
        db.execute("INSERT OR IGNORE INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)", params![msg_id, account_key, raw]).unwrap();
        db.execute("INSERT OR IGNORE INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'Sent',1,?2,?3,unixepoch())", params![account_key, uid, serde_json::json!({"address": from, "sender": from}).to_string()]).unwrap();
        db.execute("INSERT OR IGNORE INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'Sent',1,?2,?3)", params![account_key, uid, msg_id]).unwrap();
        db.execute("INSERT OR IGNORE INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES(?1,'Sent',1,?2,'Sent',0,unixepoch())", params![account_key, uid]).unwrap();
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
        db4.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'Sent',1,1,?2,unixepoch())", params![account_b, serde_json::json!({"address":"bob@example.test"}).to_string()]).unwrap();
        db4.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'Sent',1,1,'m-b')", [&account_b]).unwrap();
        db4.execute("INSERT INTO attachments(id,message_id,part_path,filename,mime_type,content) VALUES(2,'m-b','1','invoice.pdf','application/pdf',x'00')", []).unwrap();
        insert_invoice(&db4, 1, "4001", 1, 2, 2, "2026-01-01", "RUB", 30000, "a2", "m-b", 2, Some("7707083893"));
        let (facts4, _) = canonical_invoices(&db4).unwrap();
        assert_eq!(facts4.len(), 2, "accounts are not merged");
        let accounts: BTreeSet<String> = facts4.iter().filter_map(|f| f["accountKey"].as_str().map(str::to_string)).collect();
        assert_eq!(accounts, BTreeSet::from(["[\"imap.example.test\",993,\"alex@example.test\"]".to_string(), account_b]));
    }

    #[test]
    fn invoice_groups_are_addressable_and_latest_revision_uses_document_date() {
        let db = memory();
        let m = seed_base(&db, "alex@example.test", "alex@example.test");
        seed_orgs(&db);
        // Same invoice_id with two canonical groups (different years/buyers).
        insert_invoice(&db, 1, "1001", 1, 1, 2, "2025-03-01", "RUB", 100000, "fp1", &m, 1, Some("7707083893"));
        insert_invoice(&db, 1, "1001", 1, 2, 3, "2026-03-01", "RUB", 200000, "fp2", &m, 1, Some("7707083893"));
        let (facts, _) = canonical_invoices(&db).unwrap();
        assert_eq!(facts.len(), 2);
        let refs: BTreeSet<String> = facts.iter().filter_map(|f| f["reference"].as_str().map(str::to_string)).collect();
        assert_eq!(refs.len(), 2, "ambiguous invoice groups must have distinct references: {refs:?}");
        let ref_2025 = facts.iter().find(|f| f["year"] == "2025").unwrap()["reference"].as_str().unwrap().to_string();
        let ref_2026 = facts.iter().find(|f| f["year"] == "2026").unwrap()["reference"].as_str().unwrap().to_string();
        assert!(ref_2025.starts_with("invoice:1:1001:2025:2:RUB:"));
        let d25 = drilldown(&db, &ref_2025).unwrap();
        let d26 = drilldown(&db, &ref_2026).unwrap();
        assert_eq!(d25["fact"]["totalMinor"], 100000);
        assert_eq!(d26["fact"]["totalMinor"], 200000);
        assert_eq!(d25["revisions"].as_array().unwrap().len(), 1);
        assert_eq!(d26["revisions"].as_array().unwrap().len(), 1);
        assert!(drilldown(&db, "invoice:1:1001").is_err(), "legacy ambiguous reference must not guess a group");

        // Older revision imported later (higher id) must not replace newer document date.
        let db2 = memory();
        let m2 = seed_base(&db2, "alex@example.test", "alex@example.test");
        seed_orgs(&db2);
        insert_invoice(&db2, 2, "2002", 1, 10, 2, "2026-03-01", "RUB", 300000, "new", &m2, 1, Some("7707083893"));
        insert_invoice(&db2, 2, "2002", 1, 11, 2, "2026-01-15", "RUB", 100000, "old-imported-later", &m2, 1, Some("7707083893"));
        let (facts2, _) = canonical_invoices(&db2).unwrap();
        assert_eq!(facts2.len(), 1);
        assert_eq!(facts2[0]["latestRevisionId"], 10);
        assert_eq!(facts2[0]["totalMinor"], 300000);
        let reference = facts2[0]["reference"].as_str().unwrap();
        let detail = drilldown(&db2, reference).unwrap();
        assert_eq!(detail["fact"]["latestRevisionId"], 10);
        assert_eq!(detail["revisions"].as_array().unwrap().len(), 2);
        assert!(detail["items"].as_array().unwrap().iter().all(|i| i["totalMinor"] == 300000));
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

    #[test]
    fn analytics_aggregates_filters_compare_and_drill_down_without_mixing_currencies() {
        let db = memory();
        let m1 = seed_base(&db, "alex@example.test", "alex@example.test");
        let m2 = seed_base(&db, "alex@example.test", "client@example.test");
        seed_orgs(&db);
        db.execute("INSERT INTO crm_managers(id,name,active) VALUES(100,'Иван Менеджер',1)", []).unwrap();
        db.execute("UPDATE organizations SET manager_id=100 WHERE id=2", []).unwrap();
        insert_invoice(&db, 1, "101", 1, 1, 2, "2026-01-10", "RUB", 100000, "fp101", &m1, 1, Some("7707083893"));
        insert_invoice(&db, 2, "102", 1, 2, 2, "2026-02-10", "RUB", 200000, "fp102", &m1, 1, Some("7707083893"));
        insert_invoice(&db, 3, "103", 1, 3, 3, "2026-02-11", "USD", 5000, "fp103", &m1, 1, Some("7707083893"));
        db.execute("INSERT INTO sales_requests(id,document_id,status,customer_name,external_number) VALUES(1,1,'draft','Buyer A','Z-1')", []).unwrap();
        db.execute("INSERT INTO document_classifications(document_id,kind,confidence,reasons_json,fields_json,fingerprint,version,status) VALUES(1,'request',0.85,'[]','[{\"field\":\"inn\",\"value\":\"500100732259\"}]','f','1','verified')", []).unwrap();
        db.execute("INSERT INTO sales_request_sources(request_id,message_id,extraction_id) VALUES(1,?1,(SELECT id FROM document_extractions LIMIT 1))", [&m2]).unwrap();
        db.execute("INSERT INTO sales_request_items(request_id,ordinal,raw_description,name,quantity,unit,attributes_json,confidence) VALUES(1,1,'Bearing 2 шт','Bearing','2','шт','{}',0.9)", []).unwrap();

        let all = analytics(&db, &AnalyticsFilter::default()).unwrap();
        assert_eq!(all["metrics"]["issuedInvoices"]["count"], 3);
        assert_eq!(all["metrics"]["issuedInvoices"]["isRevenue"], false);
        assert_eq!(all["metrics"]["issuedInvoices"]["totalsByCurrency"]["RUB"]["count"], 2);
        assert_eq!(all["metrics"]["issuedInvoices"]["totalsByCurrency"]["RUB"]["totalMinor"], 300000);
        assert_eq!(all["metrics"]["issuedInvoices"]["totalsByCurrency"]["RUB"]["averageMinor"], 150000);
        assert_eq!(all["metrics"]["issuedInvoices"]["totalsByCurrency"]["USD"]["totalMinor"], 5000);
        assert_eq!(all["metrics"]["organizationsCount"], 2);
        assert_eq!(all["metrics"]["requests"], 1);
        assert_eq!(all["topOrganizations"].as_array().unwrap().len(), all["metrics"]["organizationsCount"].as_u64().unwrap() as usize);
        assert_eq!(analytics_org_name(Some("гарантирует, что отправление".into()), "123").as_deref(), Some("ИНН 123 · название требует проверки"));
        let proposals = analytics(&db, &AnalyticsFilter { document_type: Some("proposal".into()), ..Default::default() }).unwrap();
        assert_eq!(proposals["metrics"]["issuedInvoices"]["count"], 3);
        assert_eq!(proposals["metrics"]["requests"], 0);
        let personal = analytics(&db, &AnalyticsFilter { manager_names: Some(vec!["иван менеджер".into()]), ..Default::default() }).unwrap();
        assert_eq!(personal["metrics"]["issuedInvoices"]["count"], 2);
        assert_eq!(personal["metrics"]["organizationsCount"], 1);
        let ids=analytics(&db,&AnalyticsFilter{manager_ids:Some(vec![100]),..Default::default()}).unwrap();
        assert_eq!(ids["metrics"],personal["metrics"]);
        let empty=analytics(&db,&AnalyticsFilter{manager_ids:Some(vec![]),..Default::default()}).unwrap();
        assert_eq!(empty["metrics"]["issuedInvoices"]["count"],0);
        assert_eq!(empty["metrics"]["organizationsCount"],0);
        assert!(all["dynamics"].as_array().unwrap().len() >= 2);
        assert!(all["byManager"].as_array().unwrap().iter().any(|m| m["managerName"] == "Иван Менеджер" && m["invoiceCount"] == 2));
        assert_eq!(all["topOrganizations"].as_array().unwrap()[0]["organizationId"], 2);

        let feb = analytics(&db, &AnalyticsFilter { date_from: Some("2026-02-01".into()), date_to: Some("2026-02-28".into()), ..Default::default() }).unwrap();
        assert_eq!(feb["metrics"]["issuedInvoices"]["count"], 2);
        assert_eq!(feb["metrics"]["organizationsCount"], 2);
        assert_eq!(feb["metrics"]["newOrganizationsCount"], 1);
        assert_eq!(all["metrics"]["newOrganizationsCount"], Value::Null);
        assert_eq!(feb["previousPeriod"]["from"], "2026-01-04");
        assert_eq!(feb["previousPeriod"]["to"], "2026-01-31");
        assert_eq!(feb["comparison"]["issuedInvoices"]["previous"], 1);
        assert_eq!(feb["comparison"]["issuedInvoices"]["delta"], 1);
        assert_eq!(feb["comparison"]["issuedInvoices"]["percent"], 100.0);
        assert_eq!(feb["comparison"]["issuedInvoiceTotalsByCurrency"]["RUB"]["currentMinor"], 200000);
        assert_eq!(feb["comparison"]["issuedInvoiceTotalsByCurrency"]["RUB"]["previousMinor"], 100000);

        let usd = analytics(&db, &AnalyticsFilter { currency: Some("USD".into()), ..Default::default() }).unwrap();
        assert_eq!(usd["metrics"]["issuedInvoices"]["count"], 1);
        assert_eq!(usd["metrics"]["issuedInvoices"]["totalsByCurrency"]["USD"]["totalMinor"], 5000);
        assert!(usd["metrics"]["issuedInvoices"]["totalsByCurrency"].get("RUB").is_none());
        assert_eq!(usd["metrics"]["requests"], 0);
        let org2 = analytics(&db, &AnalyticsFilter { organization_id: Some(2), ..Default::default() }).unwrap();
        assert_eq!(org2["metrics"]["issuedInvoices"]["count"], 2);
        let manager = analytics(&db, &AnalyticsFilter { manager_id: Some(100), ..Default::default() }).unwrap();
        assert_eq!(manager["metrics"]["issuedInvoices"]["count"], 2);
        let requests_only = analytics(&db, &AnalyticsFilter { document_type: Some("request".into()), ..Default::default() }).unwrap();
        assert_eq!(requests_only["metrics"]["requests"], 1);
        assert_eq!(requests_only["metrics"]["issuedInvoices"]["count"], 0);

        let invoice_drill = drilldown(&db, "invoice:1:101").unwrap();
        assert_eq!(invoice_drill["fact"]["number"], "101");
        assert_eq!(invoice_drill["revisions"].as_array().unwrap().len(), 1);
        assert_eq!(invoice_drill["items"].as_array().unwrap().len(), 1);
        assert_eq!(invoice_drill["messages"].as_array().unwrap().len(), 1);
        let sales_drill = drilldown(&db, "sales_request:1").unwrap();
        assert_eq!(sales_drill["fact"]["customerName"], "Buyer A");
        assert_eq!(sales_drill["items"].as_array().unwrap().len(), 1);
        assert_eq!(sales_drill["messages"].as_array().unwrap().len(), 1);
        assert_eq!(sales_drill["documents"].as_array().unwrap().len(), 1);
        assert!(sales_drill["documents"][0]["attachmentId"].as_i64().is_some());
        assert!(analytics(&db, &AnalyticsFilter { date_from: Some("bad".into()), ..Default::default() }).is_err());
    }

    #[test]
    fn analytics_scale_20k_facts_keeps_totals_and_bounded_dynamics() {
        let start = date_to_unix_utc("2026-01-01").unwrap();
        let facts: Vec<AnalyticsFact> = (0..20_000).map(|i| {
            let mut value = json!({"type": "invoice", "documentType": "payment_invoice", "included": true});
            value["number"] = json!(format!("N{i}"));
            AnalyticsFact {
                value,
                reference: format!("invoice:{}:N{i}", i + 1),
                is_invoice: true,
                invoice_factura: false,
                document_type: "payment_invoice".into(),
                date: start + (i as i64 % 730) * 86_400,
                currency: "RUB".into(),
                total_minor: 100,
                organization_id: Some((i % 500) + 1),
                organization_name: Some(format!("Org {}", i % 500)),
                organization_inn: None,
                manager_id: Some((i % 10) + 1),
                manager_name: Some(format!("Manager {}", i % 10)),
                account_keys: vec![],
                included: true,
            }
        }).collect();
        let refs: Vec<&AnalyticsFact> = facts.iter().collect();
        let mut metrics = RangeMetrics::default();
        for fact in &refs { metrics.add(fact); }
        assert_eq!(metrics.invoices, 20_000);
        assert_eq!(metrics.invoice_by_currency["RUB"].total_minor, 2_000_000);
        assert_eq!(metrics.organizations.len(), 500);
        let dynamics = build_dynamics(&refs, start, start + 729 * 86_400 + 86_399);
        let buckets = dynamics.as_array().unwrap();
        assert!(!buckets.is_empty() && buckets.len() <= 400);
        let counted: i64 = buckets.iter().map(|b| b["invoiceCount"].as_i64().unwrap_or(0)).sum();
        assert_eq!(counted, 20_000);
        let (managers, top) = build_distributions(&refs, 12, Some("RUB"));
        assert_eq!(managers.len(), 10);
        assert_eq!(top.len(), 12);
        let previous = RangeMetrics::default();
        let comparison = build_comparison(&metrics, &previous);
        assert_eq!(comparison["issuedInvoices"]["current"], 20_000);
        assert_eq!(comparison["issuedInvoices"]["percent"], Value::Null);
        assert_eq!(comparison["issuedInvoiceTotalsByCurrency"]["RUB"]["currentMinor"], 2_000_000);
    }
}
