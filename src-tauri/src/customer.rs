//! Stage 9.4: aggregated client profile built from existing CRM, canonical
//! commercial read-model, control cases, counterparty reports and local mail.
use crate::commercial::{date_from_unix_utc, drilldown, AnalyticsFilter};
use crate::control::{list_cases, ControlFilter};
use crate::counterparty::get_report_with;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn err(e: impl ToString) -> String { e.to_string() }

pub(super) fn account_login(account_key: &str) -> Option<String> {
    serde_json::from_str::<Value>(account_key).ok().and_then(|v| v.get(2).and_then(|x| x.as_str()).map(str::to_string))
}

pub(super) fn linked_direction(payload: &Value, account_key: &str) -> &'static str {
    let login = account_login(account_key).unwrap_or_default();
    if login.is_empty() { return "unknown"; }
    let address = payload.get("address").and_then(|v| v.as_str()).unwrap_or("");
    let sender = payload.get("sender").and_then(|v| v.as_str()).unwrap_or("");
    let mut participants = crate::parse_participant_addresses(address);
    if participants.is_empty() { participants = crate::parse_participant_addresses(sender); }
    if participants.is_empty() { return "unknown"; }
    if participants.iter().any(|p| p.eq_ignore_ascii_case(&login)) { "outgoing" } else { "incoming" }
}

struct MailStats {
    value: Value,
}

fn mail_stats(db: &Connection, organization_id: i64) -> Result<MailStats, String> {
    let membership = crate::crm::entities::organization_archive_mail_cte();
    let sql = format!("{membership}, candidates AS (
            SELECT coalesce(ml.message_id,'local:'||l.id) AS message_id, l.id AS local_id, h.account, h.payload,
                   coalesce(h.date_utc,l.date_utc,0) AS date_utc
            FROM scoped_local_ids li JOIN local_mail l ON l.id=li.id
            LEFT JOIN mail_locations ml USING(account,folder,validity,uid)
            LEFT JOIN headers h USING(account,folder,validity,uid)
        ), ranked AS (
            SELECT *, row_number() OVER (PARTITION BY message_id ORDER BY (payload IS NOT NULL) DESC,date_utc DESC,local_id) AS rn
            FROM candidates
        ), messages AS (
            SELECT message_id,local_id,account,payload,date_utc FROM ranked WHERE rn=1
        )");
    // Stream only the sender fields for older messages; use the same Rust
    // classifier as recent messages and AI memory. Never load mail bodies.
    let mut stmt = db.prepare(&format!(
        "{sql} SELECT message_id,local_id,account,date_utc,
            CASE WHEN json_valid(payload) THEN json_extract(payload,'$.address') END,
            CASE WHEN json_valid(payload) THEN json_extract(payload,'$.sender') END,
            CASE WHEN json_valid(payload) THEN payload END
         FROM messages ORDER BY date_utc DESC,message_id DESC"
    )).map_err(err)?;
    let mut rows = stmt.query([organization_id]).map_err(err)?;
    let (mut total_messages, mut incoming, mut outgoing, mut unknown, mut min_date, mut max_date, mut undated) = (0_i64,0_i64,0_i64,0_i64,0_i64,0_i64,0_i64);
    let mut recent_messages = Vec::new();
    while let Some(row) = rows.next().map_err(err)? {
        let account_key = row.get::<_, Option<String>>(2).map_err(err)?.unwrap_or_default();
        let date_utc: i64 = row.get(3).map_err(err)?;
        let address: Option<String> = row.get(4).map_err(err)?;
        let sender: Option<String> = row.get(5).map_err(err)?;
        let direction = linked_direction(&json!({"address":address,"sender":sender}), &account_key);
        total_messages += 1;
        match direction { "incoming" => incoming += 1, "outgoing" => outgoing += 1, _ => unknown += 1 }
        if date_utc > 0 {
            if min_date == 0 || date_utc < min_date { min_date = date_utc; }
            max_date = max_date.max(date_utc);
        } else { undated += 1; }
        if recent_messages.len() >= 8 { continue; }
        let Some(payload) = row.get::<_, Option<String>>(6).map_err(err)? else { continue; };
        let Ok(mut payload_value) = serde_json::from_str::<Value>(&payload) else { continue; };
        let message_id: String = row.get(0).map_err(err)?;
        let local_id: Option<i64> = row.get(1).map_err(err)?;
        let login = account_login(&account_key).unwrap_or_default();
        if let Some(obj) = payload_value.as_object_mut() {
            if local_id.is_some() && !obj.contains_key("local_id") { obj.insert("local_id".into(), json!(local_id)); }
            if !obj.contains_key("account") { obj.insert("account".into(), json!(login)); }
        }
        let subject = payload_value.get("subject").and_then(|v| v.as_str()).unwrap_or("").chars().take(300).collect::<String>();
        let sender = payload_value.get("sender").and_then(|v| v.as_str()).unwrap_or("").chars().take(300).collect::<String>();
        let address = payload_value.get("address").and_then(|v| v.as_str()).unwrap_or("").chars().take(300).collect::<String>();
        let preview = payload_value.get("preview").and_then(|v| v.as_str()).unwrap_or("").chars().take(240).collect::<String>();
        recent_messages.push(json!({
            "messageId": message_id, "login": login, "header": payload_value,
            "direction": direction, "dateUtc": date_utc,
            "date": if date_utc > 0 { date_from_unix_utc(date_utc) } else { String::new() },
            "subject": subject, "sender": sender, "address": address, "preview": preview,
        }));
    }
    let last_contact = recent_messages.first().cloned().unwrap_or(Value::Null);
    let last_contact_brief = if last_contact.is_null() { Value::Null } else {
        json!({
            "dateUtc": last_contact.get("dateUtc").cloned().unwrap_or(Value::Null),
            "date": last_contact.get("date").cloned().unwrap_or(Value::Null),
            "direction": last_contact.get("direction").cloned().unwrap_or(Value::Null),
            "subject": last_contact.get("subject").cloned().unwrap_or(Value::Null),
            "login": last_contact.get("login").cloned().unwrap_or(Value::Null),
            "header": last_contact.get("header").cloned().unwrap_or(Value::Null),
        })
    };
    let value = json!({
        "totalMessages": total_messages,
        "incomingCount": incoming,
        "outgoingCount": outgoing,
        "unknownDirectionCount": unknown,
        "undatedCount": undated,
        "period": {
            "from": if min_date > 0 { json!(date_from_unix_utc(min_date)) } else { Value::Null },
            "to": if max_date > 0 { json!(date_from_unix_utc(max_date)) } else { Value::Null },
            "fromUnix": if min_date > 0 { json!(min_date) } else { Value::Null },
            "toUnix": if max_date > 0 { json!(max_date) } else { Value::Null },
        },
        "lastContact": last_contact_brief,
        "recentMessages": recent_messages,
        "limitations": "Учитываются только локально сохранённые письма, связанные с организацией через подтверждённые связи CRM или однозначные адреса подтверждённых контактов; конфликтующие и несохранённые письма не входят в статистику.",
    });
    Ok(MailStats { value })
}

fn recent_document_and_message(db: &Connection, fact: &Value) -> Result<(Value, Value), String> {
    let reference = fact.get("reference").and_then(|v| v.as_str()).unwrap_or("");
    let mut message = Value::Null;
    if !reference.is_empty() {
        if let Ok(detail) = drilldown(db, reference) {
            if let Some(first) = detail.get("messages").and_then(|v| v.as_array()).and_then(|a| a.first()) {
                message = first.clone();
            }
        }
    }
    let mut document = Value::Null;
    if let Some(invoice_id) = fact.get("invoiceId").and_then(|v| v.as_i64()) {
        let row: Option<(i64, i64, String, String)> = db.query_row(
            "SELECT d.id,a.id,a.filename,a.mime_type FROM invoice_sources s JOIN invoice_revisions r ON r.id=s.revision_id
             JOIN documents d ON d.attachment_id=s.attachment_id JOIN attachments a ON a.id=s.attachment_id
             WHERE r.invoice_id=?1 ORDER BY s.id LIMIT 1",
            [invoice_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).optional().map_err(err)?;
        if let Some((document_id, attachment_id, filename, mime)) = row {
            document = json!({
                "documentId": document_id, "attachmentId": attachment_id, "filename": filename, "mimeType": mime,
                "login": message.get("login").cloned().unwrap_or(Value::Null),
                "header": message.get("header").cloned().unwrap_or(Value::Null),
            });
        }
    } else if let Some(document_id) = fact.get("documentId").and_then(|v| v.as_i64()) {
        let row: Option<(i64, String, String)> = db.query_row(
            "SELECT a.id,a.filename,a.mime_type FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=?1",
            [document_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional().map_err(err)?;
        if let Some((attachment_id, filename, mime)) = row {
            document = json!({
                "documentId": document_id, "attachmentId": attachment_id, "filename": filename, "mimeType": mime,
                "login": message.get("login").cloned().unwrap_or(Value::Null),
                "header": message.get("header").cloned().unwrap_or(Value::Null),
            });
        }
    }
    Ok((document, message))
}

fn recent_commercial_documents(db: &Connection, facts: &[Value]) -> Result<Vec<Value>, String> {
    let mut sorted: Vec<&Value> = facts.iter().collect();
    sorted.sort_by(|a, b| b.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0).cmp(&a.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0)));
    let mut out = Vec::new();
    for fact in sorted.into_iter().take(8) {
        let (document, message) = recent_document_and_message(db, fact)?;
        let date_utc = fact.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0);
        let date_text = fact.get("invoiceDate").and_then(|v| v.as_str()).map(str::to_string)
            .or_else(|| if date_utc > 0 { Some(date_from_unix_utc(date_utc)) } else { None });
        out.push(json!({
            "reference": fact.get("reference").cloned().unwrap_or(Value::Null),
            "documentType": fact.get("documentType").cloned().unwrap_or(Value::Null),
            "number": fact.get("number").cloned().or_else(|| fact.get("externalNumber").cloned()).unwrap_or(Value::Null),
            "date": date_text, "dateUtc": date_utc,
            "currency": fact.get("currency").cloned().unwrap_or(Value::Null),
            "totalMinor": fact.get("totalMinor").cloned().unwrap_or(Value::Null),
            "isRevenue": false,
            "document": document,
            "message": message,
        }));
    }
    Ok(out)
}

fn interest_categories(items: &[Value]) -> Vec<Value> {
    let mut groups: BTreeMap<&'static str, (String, BTreeSet<String>)> = BTreeMap::new();
    for item in items {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        let mut categories = Vec::new();
        if ["кран", "подъ", "таль", "лебед", "лебёд", "строп", "домкрат", "транспорт", "грузопод"].iter().any(|w| name.contains(w)) { categories.push(("crane", "Крановое/подъёмно-транспортное")); }
        if ["электр", "кабел", "щит", "автомат", "трансформатор", "двигател", "контактор", "реле", "провод", "светильник", "насос"].iter().any(|w| name.contains(w)) { categories.push(("electrical", "Электротехническое")); }
        for (key, label) in categories {
            let entry = groups.entry(key).or_insert_with(|| (label.to_string(), BTreeSet::new()));
            if let Some(name) = item.get("name").and_then(|v| v.as_str()) { entry.1.insert(name.chars().take(120).collect()); }
        }
    }
    groups.into_iter().map(|(key, (label, examples))| json!({
        "key": key, "label": label, "itemCount": examples.len(),
        "examples": examples.into_iter().take(5).collect::<Vec<_>>(),
        "basis": "локальная эвристика по подтверждённым товарным позициям; не подтверждённая потребность",
    })).collect()
}

fn collect_interests(db: &Connection, facts: &[Value]) -> Result<(Vec<Value>, Vec<Value>, Vec<String>), String> {
    struct InterestItem { name: String, article: Option<String>, manufacturer: Option<String>, unit: Option<String>, last_quantity: Option<String>, last_seen: i64, occurrences: i64, source_refs: BTreeSet<String>, kinds: BTreeSet<String> }
    let mut grouped: BTreeMap<super::equipment::ProductVariant, InterestItem> = BTreeMap::new();
    let mut limitations = Vec::new();
    let mut add_item = |name: &str, raw: Option<&str>, article: Option<&str>, manufacturer: Option<&str>, quantity: Option<&str>, unit: Option<&str>, attributes: &Value, kind: &str, reference: &str, date_utc: i64| {
        let clean_name = name.trim();
        if clean_name.is_empty() && raw.unwrap_or("").trim().is_empty() { return; }
        let display = if clean_name.is_empty() { raw.unwrap_or("").trim().chars().take(300).collect::<String>() } else { clean_name.chars().take(300).collect::<String>() };
        let article = article.map(str::trim).filter(|v| !v.is_empty()).map(|v| v.chars().take(120).collect::<String>());
        let manufacturer = manufacturer.map(str::trim).filter(|v| !v.is_empty()).map(|v| v.chars().take(160).collect::<String>());
        let key = super::equipment::product_variant(if clean_name.is_empty() { raw.unwrap_or("") } else { clean_name }, article.as_deref().unwrap_or(""), manufacturer.as_deref().unwrap_or(""), raw.unwrap_or(""), attributes);
        let entry = grouped.entry(key).or_insert_with(|| InterestItem { name: display, article, manufacturer, unit: None, last_quantity: None, last_seen: date_utc, occurrences: 0, source_refs: BTreeSet::new(), kinds: BTreeSet::new() });
        entry.occurrences += 1;
        if date_utc >= entry.last_seen {
            entry.last_seen = date_utc;
            entry.last_quantity = quantity.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
            entry.unit = unit.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        }
        if !reference.is_empty() && entry.source_refs.len() < 8 { entry.source_refs.insert(reference.to_string()); }
        entry.kinds.insert(kind.to_string());
    };
    for fact in facts {
        let reference = fact.get("reference").and_then(|v| v.as_str()).unwrap_or("");
        let date_utc = fact.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0);
        let doc_type = fact.get("documentType").and_then(|v| v.as_str()).unwrap_or("");
        if doc_type == "payment_invoice" {
            let Some(invoice_id) = fact.get("invoiceId").and_then(|v| v.as_i64()) else { continue; };
            let revision: Option<i64> = fact.get("latestRevisionId").and_then(|v| v.as_i64()).or_else(|| {
                db.query_row("SELECT max(id) FROM invoice_revisions WHERE invoice_id=?1", [invoice_id], |r| r.get(0)).optional().ok().flatten()
            });
            if let Some(revision_id) = revision {
                let mut stmt = db.prepare("SELECT name,code,quantity,unit FROM invoice_items WHERE revision_id=?1 ORDER BY ordinal LIMIT 100").map_err(err)?;
                let rows = stmt.query_map([revision_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))).map_err(err)?;
                for row in rows {
                    let (name, code, quantity, unit) = row.map_err(err)?;
                    add_item(&name, None, code.as_deref(), None, quantity.as_deref(), unit.as_deref(), &Value::Null, "invoice", reference, date_utc);
                }
            }
        } else if matches!(doc_type, "request" | "commercial_offer" | "contract" | "specification") {
            let Some(request_id) = fact.get("requestId").and_then(|v| v.as_i64()) else { continue; };
            let mut stmt = db.prepare("SELECT raw_description,name,article,manufacturer,quantity,unit,attributes_json FROM sales_request_items WHERE request_id=?1 ORDER BY ordinal LIMIT 100").map_err(err)?;
            let rows = stmt.query_map([request_id], |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, String>(6)?,
            ))).map_err(err)?;
            for row in rows {
                let (raw, name, article, manufacturer, quantity, unit, attributes_json) = row.map_err(err)?;
                let attributes:Value=serde_json::from_str(&attributes_json).map_err(err)?;
                add_item(name.as_deref().unwrap_or(""), Some(&raw), article.as_deref(), manufacturer.as_deref(), quantity.as_deref(), unit.as_deref(), &attributes, doc_type, reference, date_utc);
            }
        }
    }
    let mut items: Vec<InterestItem> = grouped.into_values().collect();
    items.sort_by(|a, b| b.occurrences.cmp(&a.occurrences).then_with(|| b.last_seen.cmp(&a.last_seen)).then_with(|| a.name.cmp(&b.name)));
    let total_items = items.len();
    let out: Vec<Value> = items.into_iter().take(15).map(|item| json!({
        "name": item.name, "article": item.article, "manufacturer": item.manufacturer,
        "unit": item.unit, "lastQuantity": item.last_quantity, "lastSeen": if item.last_seen > 0 { json!(date_from_unix_utc(item.last_seen)) } else { Value::Null },
        "lastSeenUnix": item.last_seen, "occurrences": item.occurrences,
        "sourceRefs": item.source_refs, "kinds": item.kinds,
    })).collect();
    let categories = interest_categories(&out);
    if out.is_empty() {
        limitations.push("Подтверждённые товарные позиции в счетах/заявках/КП не найдены; интересы клиента не определены.".to_string());
    } else if total_items > out.len() {
        limitations.push(format!("Показаны первые {} из {} уникальных позиций.", out.len(), total_items));
    }
    Ok((out, categories, limitations))
}

fn counterparty_summary(db: &Connection, organization_id: i64, now: i64) -> Result<Value, String> {
    let response = get_report_with(db, organization_id, None, now)?;
    let history_count = response.get("history").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
    let report = response.get("report").cloned().unwrap_or(Value::Null);
    if report.is_null() {
        return Ok(json!({
            "hasReport": false, "historyCount": history_count,
            "limitations": ["Проверка контрагента ещё не выполнялась; откройте вкладку «Проверка контрагента» и запустите её вручную."],
        }));
    }
    let risks = report.pointer("/facts/risks").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let high_risks = risks.iter().filter(|r| r.get("severity").and_then(|v| v.as_str()) == Some("high")).count();
    let finance = report.pointer("/facts/finance").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let latest_finance = finance.last().map(|row| json!({
        "year": row.get("year").cloned().unwrap_or(Value::Null),
        "revenue": row.get("revenue").cloned().unwrap_or(Value::Null),
        "profit": row.get("profit").cloned().unwrap_or(Value::Null),
        "currency": row.get("currency").cloned().unwrap_or(json!("RUB")),
    }));
    Ok(json!({
        "hasReport": true, "historyCount": history_count,
        "reportId": report.get("reportId").cloned().unwrap_or(Value::Null),
        "checkedAt": report.get("checkedAt").cloned().unwrap_or(Value::Null),
        "expiresAt": report.get("expiresAt").cloned().unwrap_or(Value::Null),
        "cacheStatus": report.get("cacheStatus").cloned().unwrap_or(Value::Null),
        "status": report.get("status").cloned().unwrap_or(Value::Null),
        "legalStatus": report.pointer("/facts/legal/status").cloned().unwrap_or(Value::Null),
        "registrationDate": report.pointer("/facts/legal/registrationDate").cloned().unwrap_or(Value::Null),
        "director": report.pointer("/facts/legal/director").cloned().unwrap_or(Value::Null),
        "latestFinance": latest_finance,
        "risksCount": risks.len(),
        "highRisksCount": high_risks,
        "sourcesCount": report.get("sources").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0),
        "webSearchUsed": report.pointer("/ai/webSearchUsed").and_then(|v| v.as_bool()).unwrap_or(false),
        "limitations": report.get("limitations").cloned().unwrap_or_else(|| json!([])),
        "disclaimer": report.get("disclaimer").cloned().unwrap_or(Value::Null),
    }))
}

// Manual classification is bound to the current INN, not a mutable name.
const PROFILE_KINDS:&[&str]=&["consumer","strategic_intermediary","occasional_intermediary","unknown"];
fn infer_customer_kind(codes:&[String])->(&'static str,&'static str){
    let wholesale=codes.iter().any(|c|c.starts_with("46.69")||c.starts_with("46.62")||c.starts_with("46.63"));
    let industry=codes.iter().any(|c|matches!(c.split('.').next(),Some("24"|"25"|"28"|"29"|"30")));
    match (wholesale,industry){
        (true,false)=>("intermediary","Профильная оптовая деятельность; роль и стратегическая значимость не подтверждены."),
        (false,true)=>("consumer","Промышленная деятельность; возможный конечный потребитель, применение оборудования не подтверждено."),
        (true,true)=>("unknown","Смешанная промышленная и оптовая деятельность; роль не определена."),
        _=>("unknown","Недостаточно достоверных признаков профиля."),
    }
}
fn customer_kind(db:&Connection,id:i64,now:i64)->Result<Value,String>{
    let inn:String=db.query_row("SELECT inn FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL",[id],|r|r.get(0)).map_err(err)?;
    let key=format!("customer-kind-v1:{id}");
    let manual:Option<String>=db.query_row("SELECT payload FROM settings WHERE key=?1",[&key],|r|r.get(0)).optional().map_err(err)?;
    if let Some(value)=manual.as_deref().and_then(|s|serde_json::from_str::<Value>(s).ok()){
        if value["inn"].as_str()==Some(inn.as_str())&&value["kind"].as_str().is_some_and(|k|PROFILE_KINDS.contains(&k)){
            return Ok(json!({"kind":value["kind"],"source":"manual","reason":value["reason"],"updatedAt":value["updatedAt"]}));
        }
    }
    let report:Option<(i64,i64,String)>=db.query_row("SELECT id,checked_at,report_json FROM counterparty_reports WHERE organization_id=?1 AND inn=?2 AND expires_at>?3 AND checked_at<=?3 ORDER BY checked_at DESC,id DESC LIMIT 1",rusqlite::params![id,inn,now],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(err)?;
    if let Some((report_id,checked_at,raw))=report{
        if let Ok(value)=serde_json::from_str::<Value>(&raw){
            let mut codes=Vec::new();
            // Only confirmed DaData facts, not merged unverified web claims.
            for row in value["confirmedFacts"].as_array().into_iter().flatten(){
                if !row["sourceIds"].as_array().is_some_and(|a|a.iter().any(|v|v=="s-dadata")){continue;}
                if let Some(code)=row["text"].as_str().and_then(|s|s.strip_prefix("ОКВЭД ")).and_then(|s|s.split_whitespace().next()){
                    if code.len()<=12&&code.chars().all(|c|c.is_ascii_digit()||c=='.'){codes.push(code.to_string());}
                }
            }
            codes.sort();codes.dedup();
            let (kind,reason)=infer_customer_kind(&codes);
            return Ok(json!({"kind":kind,"source":"hypothesis","reason":reason,"codes":codes,"reportId":report_id,"updatedAt":checked_at}));
        }
    }
    Ok(json!({"kind":"unknown","source":"none","reason":"Нет актуальной подтверждённой проверки контрагента."}))
}
#[tauri::command(async)]
pub(super) fn customer_profile_kind(organization_id:i64,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    customer_kind(&db,organization_id,unix_now())
}
#[tauri::command(async)]
pub(super) fn customer_set_profile_kind(organization_id:i64,kind:Option<String>,reason:String,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=rusqlite::Transaction::new_unchecked(&db,rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let inn:String=tx.query_row("SELECT inn FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL",[organization_id],|r|r.get(0)).map_err(err)?;
    let key=format!("customer-kind-v1:{organization_id}");
    if let Some(kind)=kind{
        if !PROFILE_KINDS.contains(&kind.as_str())||reason.trim().is_empty()||reason.chars().count()>500{return Err("Выберите профиль и укажите основание (до 500 символов)".into());}
        tx.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,?2)",rusqlite::params![key,json!({"inn":inn,"kind":kind,"reason":reason.trim(),"updatedAt":unix_now()}).to_string()]).map_err(err)?;
    }else{
        tx.execute("DELETE FROM settings WHERE key=?1",[key]).map_err(err)?;
    }
    let result=customer_kind(&tx,organization_id,unix_now())?;
    tx.commit().map_err(err)?;
    Ok(result)
}

pub(super) fn build_profile(db: &Connection, organization_id: i64, now: i64) -> Result<Value, String> {
    let detail = crate::crm::entities::organization_detail(db, organization_id)?;
    let organization = json!({
        "id": detail.id, "inn": detail.inn, "kpp": detail.kpp, "ogrn": detail.ogrn,
        "name": detail.name, "shortName": detail.short_name,
        "legalAddress": detail.legal_address, "actualAddress": detail.actual_address,
        "region": detail.region, "city": detail.city, "federalDistrict": detail.federal_district,
        "website": detail.website, "serviceRegion": detail.service_region,
        "archivedAt": detail.archived_at, "dataUpdatedAt": detail.data_updated_at,
        "manager": detail.manager.as_ref().map(|m| json!({"id": m.id, "name": m.name})).unwrap_or(Value::Null),
        "contactsCount": detail.contacts.len(), "phonesCount": detail.phones.len(),
        "emailsCount": detail.emails.len(), "domainsCount": detail.domains.len(),
        "branchesCount": detail.branches.len(), "notesCount": detail.note_items.len(),
    });
    let mail = mail_stats(db, organization_id)?;
    let analytics_value = super::commercial::analytics_with_profile(db, &AnalyticsFilter { organization_id: Some(organization_id), ..Default::default() },Some(organization_id))?;
    let metrics = analytics_value.get("metrics").cloned().unwrap_or_else(|| json!({}));
    let dynamics = analytics_value.get("dynamics").cloned().unwrap_or_else(|| json!([]));
    let facts = analytics_value.get("facts").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let recent_documents = recent_commercial_documents(db, &facts)?;
    let payment_summary = analytics_value.get("paymentSummary").cloned().unwrap_or(Value::Null);
    let (interests, interest_categories, interest_limitations) = collect_interests(db, &facts)?;
    let activity_period = {
        let dates: Vec<i64> = facts.iter().filter_map(|f| f.get("dateUtc").and_then(|v| v.as_i64()).filter(|d| *d > 0)).collect();
        match (dates.iter().min().copied(), dates.iter().max().copied()) {
            (Some(min), Some(max)) => json!({"from": date_from_unix_utc(min), "to": date_from_unix_utc(max), "fromUnix": min, "toUnix": max}),
            _ => Value::Null,
        }
    };
    let control_value = list_cases(db, &ControlFilter { organization_id: Some(organization_id), status: Some("all".into()), tab: Some("all".into()), sort: Some("priority".into()), ..Default::default() }, now)?;
    let all_cases = control_value.get("cases").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut open_questions = Vec::new();
    let mut snoozed_count = 0usize;
    let mut done_count = 0usize;
    let mut manual_links = 0usize;
    for case in &all_cases {
        if case.get("organizationLinkStatus").and_then(|v| v.as_str()) == Some("confirmed_manual") { manual_links += 1; }
        match case.get("status").and_then(|v| v.as_str()).unwrap_or("active") {
            "done" => done_count += 1,
            "snoozed" => snoozed_count += 1,
            _ => {
                if open_questions.len() < 10 {
                    open_questions.push(json!({
                        "caseKey": case.get("caseKey").cloned().unwrap_or(Value::Null),
                        "tab": case.get("tab").cloned().unwrap_or(Value::Null),
                        "type": case.get("type").cloned().unwrap_or(Value::Null),
                        "title": case.get("title").cloned().unwrap_or(Value::Null),
                        "reason": case.get("reason").cloned().unwrap_or(Value::Null),
                        "daysWaiting": case.get("daysWaiting").cloned().unwrap_or(json!(0)),
                        "dueDate": case.get("dueDate").cloned().unwrap_or(Value::Null),
                        "priority": case.get("priority").cloned().unwrap_or_else(|| json!({})),
                        "status": case.get("status").cloned().unwrap_or(Value::Null),
                        "reopened": case.get("reopened").cloned().unwrap_or(json!(false)),
                        "factReference": case.get("factReference").cloned().unwrap_or(Value::Null),
                        "organizationLinkStatus": case.get("organizationLinkStatus").cloned().unwrap_or(Value::Null),
                        "primaryMessage": case.get("primaryMessage").cloned().unwrap_or(Value::Null),
                        "latestMessage": case.get("latestMessage").cloned().unwrap_or(Value::Null),
                    }));
                }
            }
        }
    }
    let open_total = all_cases.iter().filter(|c| matches!(c.get("status").and_then(|v| v.as_str()), Some("active" | "reopened"))).count();
    let counterparty = counterparty_summary(db, organization_id, now)?;
    let quality = analytics_value.get("quality").cloned().unwrap_or_else(|| json!({}));
    let mut limitations: Vec<String> = vec![
        mail.value.get("limitations").and_then(|v| v.as_str()).unwrap_or("История писем ограничена локально сохранёнными подтверждёнными связями.").to_string(),
        "Суммы выставленных счетов показаны integer minor units раздельно по валютам, не суммируются между валютами и не являются выручкой; версии и дубликаты не суммируются.".to_string(),
        "История и показатели ограничены локальными данными; неподтверждённые связи и письма без сохранённых заголовков не учитываются.".to_string(),
    ];
    limitations.extend(interest_limitations);
    if !counterparty.get("hasReport").and_then(|v| v.as_bool()).unwrap_or(false) {
        limitations.push("Проверка контрагента ещё не выполнялась.".to_string());
    }
    if mail.value.get("unknownDirectionCount").and_then(|v| v.as_i64()).unwrap_or(0) > 0 {
        limitations.push("Часть связанных писем не имеет сохранённых заголовков/отправителя; их направление не определено.".to_string());
    }
    let mut seen_limits = BTreeSet::new();
    limitations.retain(|item| seen_limits.insert(item.clone()));
    let profile = json!({
        "organizationId": organization_id,
        "memory": super::customer_memory::snapshot(db, organization_id)?,
        "generatedAt": now,
        "organization": organization,
        "mail": mail.value,
        "commercial": {
            "issuedInvoices": metrics.get("issuedInvoices").cloned().unwrap_or_else(|| json!({})),
            "invoiceFacturaUpd": metrics.get("invoiceFacturaUpd").cloned().unwrap_or_else(|| json!({})),
            "commercialOffers": metrics.get("commercialOffers").cloned().unwrap_or(json!(0)),
            "requests": metrics.get("requests").cloned().unwrap_or(json!(0)),
            "contracts": metrics.get("contracts").cloned().unwrap_or(json!(0)),
            "specifications": metrics.get("specifications").cloned().unwrap_or(json!(0)),
            "activityPeriod": activity_period,
            "dynamics": dynamics,
            "dynamicsGranularity": analytics_value.get("dynamicsGranularity").cloned().unwrap_or(Value::Null),
            "recentDocuments": recent_documents,
            "paymentSummary": payment_summary,
            "isRevenue": false,
        },
        "interests": interests,
        "interestCategories": interest_categories,
        "openQuestions": open_questions,
        "openQuestionsCount": open_total,
        "snoozedQuestionsCount": snoozed_count,
        "closedQuestionsCount": done_count,
        "counterparty": counterparty,
        "dataQuality": {
            "includedFacts": quality.get("includedFacts").cloned().unwrap_or(json!(0)),
            "excludedFacts": quality.get("excludedFacts").cloned().unwrap_or(json!(0)),
            "reviewQueueCount": quality.get("reviewQueueCount").cloned().unwrap_or(json!(0)),
            "manualControlLinks": manual_links,
            "deduplication": "canonical_invoices/canonical_sales: версии и дубликаты не суммируются, ручные правки учитываются через canonical read-model",
            "coverage": quality.get("coverage").cloned().unwrap_or(Value::Null),
        },
        "dataSources": [
            {"kind": "crm", "label": "Карточка организации, контакты, менеджер, заметки"},
            {"kind": "mail", "label": "Локальный почтовый архив по подтверждённым связям"},
            {"kind": "commercial", "label": "Каноническая коммерческая read-model (счета/КП/заявки/позиции)"},
            {"kind": "control", "label": "Открытые вопросы control.rs"},
            {"kind": "counterparty", "label": "Последний сохранённый отчёт проверки контрагента"},
        ],
        "limitations": limitations,
        "disclaimer": "Коммерческие выводы и интересы — гипотезы по подтверждённым позициям; отсутствие данных не означает отсутствие потребности, оплаты или риска.",
    });
    Ok(profile)
}

pub(super) fn ai_input(profile: &Value) -> Value {
    let mail = &profile["mail"];
    let commercial = &profile["commercial"];
    let recent_messages: Vec<Value> = mail.get("recentMessages").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(6).map(|m| json!({
        "direction": m.get("direction").cloned().unwrap_or(Value::Null),
        "date": m.get("date").cloned().unwrap_or(Value::Null),
        "subject": m.get("subject").and_then(|v| v.as_str()).unwrap_or("").chars().take(140).collect::<String>(),
        "preview": m.get("preview").and_then(|v| v.as_str()).unwrap_or("").chars().take(180).collect::<String>(),
    })).collect();
    let interests: Vec<Value> = profile.get("interests").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(8).map(|i| json!({
        "name": i.get("name").cloned().unwrap_or(Value::Null),
        "article": i.get("article").cloned().unwrap_or(Value::Null),
        "manufacturer": i.get("manufacturer").cloned().unwrap_or(Value::Null),
        "unit": i.get("unit").cloned().unwrap_or(Value::Null),
        "lastQuantity": i.get("lastQuantity").cloned().unwrap_or(Value::Null),
        "occurrences": i.get("occurrences").cloned().unwrap_or(Value::Null),
        "kinds": i.get("kinds").cloned().unwrap_or(Value::Null),
        "lastSeen": i.get("lastSeen").cloned().unwrap_or(Value::Null),
    })).collect();
    let categories: Vec<Value> = profile.get("interestCategories").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(6).map(|c| json!({
        "key": c.get("key").cloned().unwrap_or(Value::Null), "label": c.get("label").cloned().unwrap_or(Value::Null),
        "itemCount": c.get("itemCount").cloned().unwrap_or(Value::Null), "examples": c.get("examples").cloned().unwrap_or(Value::Null),
    })).collect();
    let open_questions: Vec<Value> = profile.get("openQuestions").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(8).map(|q| json!({
        "tab": q.get("tab").cloned().unwrap_or(Value::Null), "title": q.get("title").cloned().unwrap_or(Value::Null),
        "reason": q.get("reason").cloned().unwrap_or(Value::Null), "daysWaiting": q.get("daysWaiting").cloned().unwrap_or(Value::Null),
        "status": q.get("status").cloned().unwrap_or(Value::Null), "priority": q.get("priority").cloned().unwrap_or(Value::Null),
        "dueDate": q.get("dueDate").cloned().unwrap_or(Value::Null),
    })).collect();
    let dynamics: Vec<Value> = commercial.get("dynamics").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().rev().take(12).collect::<Vec<_>>().into_iter().rev().map(|b| json!({
        "label": b.get("label").cloned().unwrap_or(Value::Null),
        "invoiceCount": b.get("invoiceCount").cloned().unwrap_or(json!(0)),
        "invoiceTotalsByCurrency": b.get("invoiceTotalsByCurrency").cloned().unwrap_or_else(|| json!({})),
        "commercialOffers": b.get("commercialOffers").cloned().unwrap_or(json!(0)),
        "requests": b.get("requests").cloned().unwrap_or(json!(0)),
    })).collect();
    let recent_documents: Vec<Value> = commercial.get("recentDocuments").and_then(|v| v.as_array()).cloned().unwrap_or_default().into_iter().take(5).map(|d| json!({
        "documentType": d.get("documentType").cloned().unwrap_or(Value::Null),
        "number": d.get("number").cloned().unwrap_or(Value::Null),
        "date": d.get("date").cloned().unwrap_or(Value::Null),
        "currency": d.get("currency").cloned().unwrap_or(Value::Null),
        "totalMinor": d.get("totalMinor").cloned().unwrap_or(Value::Null),
        "isRevenue": false,
    })).collect();
    // Only matched payment aggregates and invoice status; never send bank identifiers or payment evidence.
    let payments = &commercial["paymentSummary"];
    let recent_payments: Vec<Value> = payments["recentInvoices"].as_array().into_iter().flatten().take(4).map(|p| json!({
        "number":p["number"], "date":p["date"], "currency":p["currency"], "totalMinor":p["totalMinor"],
        "state":p["payment"]["state"], "receivedMinor":p["payment"]["receivedMinor"],
    })).collect();
    let payment_input = if payments.is_object() && payments.get("error").is_none() {
        json!({"totalsByCurrency":payments["totalsByCurrency"],"invoiceCount":payments["invoiceCount"],"recentInvoices":recent_payments})
    } else { Value::Null };
    let org = &profile["organization"];
    json!({
        "organization": {
            "name": org.get("name").cloned().or_else(|| org.get("shortName").cloned()).unwrap_or(Value::Null),
            "inn": org.get("inn").cloned().unwrap_or(Value::Null),
            "region": org.get("region").cloned().unwrap_or(Value::Null),
        },
        "mail": {
            "totalMessages": mail.get("totalMessages").cloned().unwrap_or(json!(0)),
            "incomingCount": mail.get("incomingCount").cloned().unwrap_or(json!(0)),
            "outgoingCount": mail.get("outgoingCount").cloned().unwrap_or(json!(0)),
            "period": mail.get("period").cloned().unwrap_or(Value::Null),
            "lastContact": {
                "date": mail.pointer("/lastContact/date").cloned().unwrap_or(Value::Null),
                "direction": mail.pointer("/lastContact/direction").cloned().unwrap_or(Value::Null),
                "subject": mail.pointer("/lastContact/subject").cloned().unwrap_or(Value::Null),
            },
        },
        "commercial": {
            "issuedInvoices": commercial.get("issuedInvoices").cloned().unwrap_or_else(|| json!({})),
            "invoiceFacturaUpd": commercial.get("invoiceFacturaUpd").cloned().unwrap_or_else(|| json!({})),
            "commercialOffers": commercial.get("commercialOffers").cloned().unwrap_or(json!(0)),
            "requests": commercial.get("requests").cloned().unwrap_or(json!(0)),
            "contracts": commercial.get("contracts").cloned().unwrap_or(json!(0)),
            "specifications": commercial.get("specifications").cloned().unwrap_or(json!(0)),
            "activityPeriod": commercial.get("activityPeriod").cloned().unwrap_or(Value::Null),
            "dynamicsLast": dynamics,
            "recentDocuments": recent_documents,
            "paymentSummary": payment_input,
            "isRevenue": false,
        },
        "interests": interests,
        "interestCategories": categories,
        "openQuestionsCount": profile.get("openQuestionsCount").cloned().unwrap_or(json!(0)),
        "snoozedQuestionsCount": profile.get("snoozedQuestionsCount").cloned().unwrap_or(json!(0)),
        "openQuestions": open_questions,
        "counterparty": {
            "hasReport": profile.pointer("/counterparty/hasReport").cloned().unwrap_or(json!(false)),
            "status": profile.pointer("/counterparty/status").cloned().unwrap_or(Value::Null),
            "cacheStatus": profile.pointer("/counterparty/cacheStatus").cloned().unwrap_or(Value::Null),
            "legalStatus": profile.pointer("/counterparty/legalStatus").cloned().unwrap_or(Value::Null),
            "risksCount": profile.pointer("/counterparty/risksCount").cloned().unwrap_or(json!(0)),
            "highRisksCount": profile.pointer("/counterparty/highRisksCount").cloned().unwrap_or(json!(0)),
            "checkedAt": profile.pointer("/counterparty/checkedAt").cloned().unwrap_or(Value::Null),
        },
        "recentMessages": recent_messages,
        "limitations": profile.get("limitations").cloned().unwrap_or_else(|| json!([])),
    })
}

#[cfg(test)]
pub(super) fn ai_summary_with_transport(db:&Connection,organization_id:i64,force:bool,now:i64,transport:&dyn crate::ai::AiTransport,token_override:Option<&str>)->Result<Value,String>{
    ai_summary_with_model(db,organization_id,force,now,transport,token_override,false)
}

fn ai_summary_with_model(
    db: &Connection,
    organization_id: i64,
    force: bool,
    now: i64,
    transport: &dyn crate::ai::AiTransport,
    token_override: Option<&str>,
    free_only: bool,
) -> Result<Value, String> {
    let profile = build_profile(db, organization_id, now)?;
    let mut input = ai_input(&profile);
    let kind = customer_kind(db, organization_id, now)?;
    input["customerKind"] = json!({"kind":kind["kind"],"source":kind["source"],"codes":kind["codes"]});
    let budget = crate::ai::customer_summary_context_budget(db);
    let mut evidence = super::customer_memory::summary_evidence(&profile["memory"]);
    while !evidence.is_empty() {
        input["historyEvidence"] = json!(evidence);
        if input.to_string().chars().count() <= budget { break; }
        evidence.pop();
    }
    if evidence.is_empty() { input.as_object_mut().unwrap().remove("historyEvidence"); }
    let result = crate::ai::customer_summary_with_model(db, transport, token_override, &input, force, free_only)?;
    Ok(json!({"organizationId": organization_id, "input": input, "report": result}))
}

// Resolve the exact source message and account before reading commercial
// facts. Saved links are used only while their source revision is current.
fn current_commercial_context(db:&Connection,org:i64,local_id:i64)->Result<Value,String>{
    let source:Option<(String,String)>=db.query_row("SELECT ml.message_id,l.account FROM local_mail l JOIN mail_locations ml ON ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid WHERE l.id=?1",[local_id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
    let Some((message,account))=source else{return Ok(json!({"requests":[],"proposals":[],"linksReady":false}));};
    let saved=super::commercial_memory::saved_proposal_links(db)?;
    let links_ready=saved.is_some();
    let mut request_ids:BTreeSet<i64>=BTreeSet::new();
    let mut proposal_refs:BTreeSet<String>=BTreeSet::new();
    let mut stmt=db.prepare("SELECT DISTINCT request_id FROM sales_request_sources WHERE message_id=?1 ORDER BY request_id LIMIT 12").map_err(err)?;
    for row in stmt.query_map([&message],|r|r.get::<_,i64>(0)).map_err(err)?{request_ids.insert(row.map_err(err)?);}
    let mut linked_requests=BTreeSet::new();
    for link in saved.as_deref().unwrap_or(&[]){
        if link["organizationId"].as_i64()!=Some(org)||link["accountKey"].as_str()!=Some(account.as_str()){continue;}
        if link["requestMessageId"].as_str()!=Some(message.as_str())&&link["proposalMessageId"].as_str()!=Some(message.as_str()){continue;}
        if let Some(id)=link["requestReference"].as_str().and_then(|s|s.strip_prefix("sales_request:")).and_then(|s|s.parse::<i64>().ok()){request_ids.insert(id);linked_requests.insert(id);}
        if let Some(reference)=link["proposalReference"].as_str(){if proposal_refs.len()<12{proposal_refs.insert(reference.to_string());}}
    }
    let mut requests=Vec::new();let mut proposals=Vec::new();
    for id in request_ids.into_iter().take(12){
        let (facts,_)=super::commercial::canonical_sales_live(db,Some(id))?;
        for fact in facts{
            if fact["included"]!=true{continue;}
            let kind=fact["documentType"].as_str().unwrap_or("");
            if !matches!((kind,fact["direction"].as_str()),("request",Some("incoming"))|("commercial_offer",Some("outgoing_confirmed"))){continue;}
            // Every verified organization attached to this fact must agree.
            let (count,owner):(i64,Option<i64>)=db.query_row("SELECT count(DISTINCT organization_id),min(organization_id) FROM (SELECT v.organization_id FROM sales_request_sources s JOIN crm_verified_message_links v ON v.message_id=s.message_id WHERE s.request_id=?1 UNION SELECT v.organization_id FROM sales_request_sources s JOIN mail_locations ml ON ml.message_id=s.message_id JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid JOIN crm_verified_mail_links v ON v.local_id=l.id WHERE s.request_id=?1)",[id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
            if count!=1||owner!=Some(org){continue;}
            let source:Option<(String,i64)>=db.query_row("SELECT h.payload,coalesce(h.date_utc,0) FROM sales_request_sources s JOIN mail_locations ml ON ml.message_id=s.message_id JOIN headers h ON h.account=ml.account AND h.folder=ml.folder AND h.validity=ml.validity AND h.uid=ml.uid WHERE s.request_id=?1 AND ml.account=?2 ORDER BY (s.message_id=?3) DESC,h.date_utc DESC LIMIT 1",rusqlite::params![id,account,message],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
            let Some((payload,date))=source else{continue;};
            let Ok(header)=serde_json::from_str::<Value>(&payload)else{continue;};
            let document:Option<(i64,String)>=db.query_row("SELECT a.id,a.filename FROM sales_requests s JOIN documents d ON d.id=s.document_id JOIN attachments a ON a.id=d.attachment_id WHERE s.id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
            let items:Vec<_>=fact["items"].as_array().into_iter().flatten().take(5).map(|item|json!({"name":item["name"].as_str().or_else(||item["rawDescription"].as_str()).unwrap_or("Позиция"),"article":item["article"],"quantity":item["quantity"],"unit":item["unit"]})).collect();
            let row=json!({"reference":fact["reference"],"kind":kind,"number":fact["externalNumber"],"date":if date>0{date_from_unix_utc(date)}else{String::new()},"subject":header["subject"],"login":account_login(&account),"header":header,"items":items,"requirements":fact["requirements"],"document":document.map(|(id,name)|json!({"attachmentId":id,"filename":name})),"linked":linked_requests.contains(&id)});
            if kind=="request"{requests.push(row);}else{proposals.push(row);}
        }
    }
    // Select invoice numbers by exact source and by saved canonical reference.
    // No archive-wide canonical invoice scan in this automatic context.
    let mut numbers=BTreeSet::new();
    let mut stmt=db.prepare("SELECT DISTINCT i.number FROM invoice_sources s JOIN invoice_revisions r ON r.id=s.revision_id JOIN invoices i ON i.id=r.invoice_id WHERE s.message_id=?1 AND r.buyer_id=?2 LIMIT 12").map_err(err)?;
    for row in stmt.query_map(rusqlite::params![message,org],|r|r.get::<_,String>(0)).map_err(err)?{numbers.insert(row.map_err(err)?);}
    for reference in &proposal_refs{
        if let Some(id)=reference.strip_prefix("invoice:").and_then(|s|s.split(':').next()).and_then(|s|s.parse::<i64>().ok()){
            if let Some(number)=db.query_row("SELECT number FROM invoices WHERE id=?1",[id],|r|r.get::<_,String>(0)).optional().map_err(err)?{numbers.insert(number);}
        }
    }
    for number in numbers.into_iter().take(12){
        let (facts,_)=super::commercial::canonical_invoices_live(db,Some(&number))?;
        for fact in &facts{
            if fact["buyer"]["id"].as_i64()!=Some(org)||fact["accountKey"].as_str()!=Some(account.as_str())||fact["included"]!=true||fact["direction"]!="outgoing_confirmed"||fact["numberCollision"]==true||fact["documentType"]!="payment_invoice"{continue;}
            let direct=fact["sourceMessages"].as_array().is_some_and(|a|a.iter().any(|v|v.as_str()==Some(message.as_str())));
            let linked=fact["reference"].as_str().is_some_and(|s|proposal_refs.contains(s));
            if !direct&&!linked{continue;}
            let Some(revision)=fact["latestRevisionId"].as_i64()else{continue;};
            let source:Option<(String,i64,String)>=db.query_row("SELECT h.payload,a.id,a.filename FROM invoice_sources s JOIN attachments a ON a.id=s.attachment_id JOIN mail_locations ml ON ml.message_id=s.message_id JOIN headers h ON h.account=ml.account AND h.folder=ml.folder AND h.validity=ml.validity AND h.uid=ml.uid WHERE s.revision_id=?1 AND ml.account=?2 ORDER BY h.date_utc DESC LIMIT 1",rusqlite::params![revision,account],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(err)?;
            let Some((payload,attachment,filename))=source else{continue;};
            let Ok(header)=serde_json::from_str::<Value>(&payload)else{continue;};
            if linked_direction(&header,&account)!="outgoing"{continue;}
            let items:Vec<_>=fact["items"].as_array().into_iter().flatten().take(5).map(|item|json!({"name":item["name"],"article":item["code"],"quantity":item["quantity"],"unit":item["unit"]})).collect();
            proposals.push(json!({"reference":fact["reference"],"kind":"payment_invoice","number":fact["number"],"date":fact["invoiceDate"],"totalMinor":fact["totalMinor"],"currency":fact["currency"],"login":account_login(&account),"header":header,"items":items,"document":{"attachmentId":attachment,"filename":filename},"linked":linked}));
            if proposals.len()>=12{break;}
        }
        if proposals.len()>=12{break;}
    }
    Ok(json!({"requests":requests,"proposals":proposals,"linksReady":links_ready}))
}

fn context_org_verified(db:&Connection,organization_id:i64,current_local_id:i64)->Result<bool,String>{
    let (count,owner):(i64,Option<i64>)=db.query_row("SELECT count(DISTINCT organization_id),min(organization_id) FROM (
        SELECT organization_id FROM crm_verified_mail_links WHERE local_id=?1
        UNION SELECT v.organization_id FROM local_mail l JOIN mail_locations ml ON ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid JOIN crm_verified_message_links v ON v.message_id=ml.message_id WHERE l.id=?1
    )",[current_local_id],|row|Ok((row.get(0)?,row.get(1)?))).map_err(err)?;
    Ok(count==1&&owner==Some(organization_id))
}
fn customer_context(db:&Connection,organization_id:i64,current_local_id:i64)->Result<Value,String>{
    if !context_org_verified(db,organization_id,current_local_id)?{return Ok(json!({"verified":false}));}
    let current=current_commercial_context(db,organization_id,current_local_id);
    Ok(json!({"verified":true,"current":current.as_ref().ok(),"currentUnavailable":current.is_err()}))
}

#[tauri::command(async)]
pub(super) fn customer_mail_context(organization_id:i64,current_local_id:i64,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(err)?;
    let result=customer_context(&tx,organization_id,current_local_id)?;
    tx.commit().map_err(err)?;
    Ok(result)
}

#[tauri::command(async)]
pub(super) fn customer_context_payment(organization_id:i64,current_local_id:i64,reference:String,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(err)?;
    if !context_org_verified(&tx,organization_id,current_local_id)?{return Err("Связь письма с клиентом не подтверждена однозначно".into());}
    let current=current_commercial_context(&tx,organization_id,current_local_id)?;
    if !current["proposals"].as_array().is_some_and(|rows|rows.iter().any(|row|row["kind"]=="payment_invoice"&&row["reference"].as_str()==Some(reference.as_str()))){return Err("Счёт больше не связан с открытым письмом".into());}
    let detail=drilldown(&tx,&reference)?;
    Ok(detail["payment"].clone())
}

#[tauri::command(async)]
pub(super) fn customer_profile(organization_id: i64, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    build_profile(&db, organization_id, unix_now())
}

#[tauri::command(async)]
pub(super) fn customer_ai_summary(organization_id: i64, force: Option<bool>, free_only: Option<bool>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    ai_summary_with_model(&db, organization_id, force.unwrap_or(false), unix_now(), &crate::ai::CurlTransport, None, free_only.unwrap_or(false))
}

#[tauri::command(async)]
pub(super) fn customer_memory_refresh(organization_id:i64,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    super::customer_memory::refresh(&db,organization_id,&crate::ai::CurlTransport,None)
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    
    fn memory() -> Connection { super::super::open_cache(std::path::Path::new(":memory:")).unwrap() }
    fn acct(login: &str) -> String { serde_json::json!(["imap.example.test", 993, login]).to_string() }
    fn now() -> i64 { date_from_unix_utc_date("2026-03-01") + 12 * 3600 }
    fn date_from_unix_utc_date(day: &str) -> i64 { crate::commercial::date_to_unix_utc(day).unwrap() }
    fn at(day: &str, hour: i64) -> i64 { date_from_unix_utc_date(day) + hour * 3600 }

    struct DummyTransport;
    impl crate::ai::AiTransport for DummyTransport {
        fn chat(&self, _url: &str, _token: &str, _body: &Value) -> Result<(u16, String), String> {
            Ok((500, "{}".into()))
        }
    }

    fn seed_orgs(db: &Connection) {
        db.execute("INSERT OR IGNORE INTO crm_managers(id,name,active) VALUES(100,'Иван Менеджер',1)", []).unwrap();
        db.execute("INSERT OR IGNORE INTO organizations(id,inn,name,ogrn,region) VALUES(1,'0000000000','Внутренний поставщик','1027700132195','Москва')", []).unwrap();
        db.execute("INSERT OR IGNORE INTO own_organizations(organization_id) VALUES(1)", []).unwrap();
        db.execute("INSERT OR IGNORE INTO organizations(id,inn,name,short_name,kpp,ogrn,region,city,manager_id) VALUES(2,'7707083893','ООО Покупатель','Покупатель','773601001','1027700132195','Москва','Москва',100)", []).unwrap();
        db.execute("INSERT OR IGNORE INTO crm_notes(entity_type,entity_id,body) VALUES('organization',2,'Секретная заметка менеджера')", []).unwrap();
        db.execute("INSERT OR IGNORE INTO contacts(id,email,name,phone) VALUES(1,'secret@example.test','Секретный Контакт','+79990000000')", []).unwrap();
        db.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(2,1)", []).unwrap();
    }

    #[test]
    fn profile_inference_is_conservative(){
        assert_eq!(infer_customer_kind(&["46.69".into()]).0,"intermediary");
        assert_eq!(infer_customer_kind(&["24.10".into()]).0,"consumer");
        assert_eq!(infer_customer_kind(&["24.10".into(),"46.69".into()]).0,"unknown");
        assert_eq!(infer_customer_kind(&[]).0,"unknown");
    }

    #[test]
    fn context_rejects_unlinked_and_ambiguous_mail(){
        let db=memory();seed_orgs(&db);
        let account=acct("manager@example.test");
        seed_msg(&db,&account,1,"ctx-current","secret@example.test",at("2026-02-10",10),"Current","<ctx-current>","INBOX",Some(2));
        seed_msg(&db,&account,2,"ctx-old","secret@example.test",at("2026-02-01",10),"Previous","<ctx-old>","INBOX",Some(2));
        seed_msg(&db,&account,3,"ctx-other","other@example.test",at("2026-02-11",10),"Unlinked","<ctx-other>","INBOX",None);
        let local_id=|uid:i64|db.query_row("SELECT id FROM local_mail WHERE account=?1 AND uid=?2",rusqlite::params![account,uid],|row|row.get::<_,i64>(0)).unwrap();
        assert_eq!(customer_context(&db,2,local_id(3)).unwrap()["verified"],false);
        assert_eq!(customer_context(&db,1,local_id(1)).unwrap()["verified"],false);
        let context=customer_context(&db,2,local_id(1)).unwrap();
        assert_eq!(context["verified"],true);
        assert!(context.get("recentMessages").is_none());
        db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(1,'ctx-current')",[]).unwrap();
        assert_eq!(customer_context(&db,2,local_id(1)).unwrap()["verified"],false);
    }

    #[allow(clippy::too_many_arguments)]
    fn seed_msg(db: &Connection, account_key: &str, uid: i64, msg_id: &str, from: &str, date_utc: i64, subject: &str, header_id: &str, folder: &str, linked_org: Option<i64>) {
        let login = account_login(account_key).unwrap_or_default();
        let raw = format!("From: {from}\r\nTo: {login}\r\nSubject: {subject}\r\n\r\nBody").into_bytes();
        db.execute("INSERT OR IGNORE INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)", rusqlite::params![msg_id, account_key, raw]).unwrap();
        db.execute("INSERT OR IGNORE INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES(?1,?2,1,?3,?2,0,?4)", rusqlite::params![account_key, folder, uid, date_utc]).unwrap();
        let local_id: i64 = db.query_row("SELECT id FROM local_mail WHERE account=?1 AND folder=?2 AND validity=1 AND uid=?3", rusqlite::params![account_key, folder, uid], |r| r.get(0)).unwrap();
        let payload = json!({"local_id":local_id,"account":login,"folder":folder,"validity":1,"uid":uid,"subject":subject,"sender":from,"address":from,"date":"2026-02-01T10:00:00Z","message_id":header_id,"preview":format!("Превью: {subject}"),"unread":false,"starred":false}).to_string();
        db.execute("INSERT OR IGNORE INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,?2,1,?3,?4,?5)", rusqlite::params![account_key, folder, uid, payload, date_utc]).unwrap();
        db.execute("INSERT OR IGNORE INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,?2,1,?3,?4)", rusqlite::params![account_key, folder, uid, msg_id]).unwrap();
        if let Some(org) = linked_org { db.execute("INSERT OR IGNORE INTO organization_messages(organization_id,message_id) VALUES(?1,?2)", rusqlite::params![org, msg_id]).unwrap(); }
    }

    fn add_document(db: &Connection, attachment_id: i64, msg_id: &str) -> i64 {
        db.execute("INSERT OR IGNORE INTO attachments(id,message_id,part_path,filename,mime_type,content) VALUES(?1,?2,'1','doc.pdf','application/pdf',x'00')", rusqlite::params![attachment_id, msg_id]).unwrap();
        db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment_id], |r| r.get(0)).unwrap()
    }

    fn insert_invoice(db: &Connection, invoice_id: i64, number: &str, revision_id: i64, buyer_id: i64, date: &str, currency: &str, total: i64, msg_id: &str, attachment_id: i64, item_name: &str, code: &str, quantity: &str, unit: &str) {
        db.execute("INSERT OR IGNORE INTO invoices(id,supplier_id,number) VALUES(?1,1,?2)", rusqlite::params![invoice_id, number]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_revisions(id,invoice_id,buyer_id,invoice_date,content_fingerprint,currency,total_minor,vat_minor,supplier_inn) VALUES(?1,?2,?3,?4,?5,?6,?7,0,'500100732259')", rusqlite::params![revision_id, invoice_id, buyer_id, date, format!("fp-{invoice_id}-{revision_id}"), currency, total]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_items(revision_id,ordinal,code,name,quantity,unit,unit_price,total_minor,vat_rate,vat_minor) VALUES(?1,1,?2,?3,?4,?5,'1.00',?6,'0%',0)", rusqlite::params![revision_id, code, item_name, quantity, unit, total]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_sources(revision_id,message_id,attachment_id) VALUES(?1,?2,?3)", rusqlite::params![revision_id, msg_id, attachment_id]).unwrap();
    }

    fn insert_sales_doc(db: &Connection, request_id: i64, document_id: i64, kind: &str, msg_id: &str, customer: &str, number: &str, items: &[(&str, &str, &str, &str)]) {
        db.execute("INSERT OR IGNORE INTO document_extractions(id,document_id,extractor,version,status) VALUES(?1,?2,'pdf','7','completed')", rusqlite::params![1000 + document_id, document_id]).unwrap();
        let fields = json!([{"field":"inn","value":"7707083893"}]).to_string();
        db.execute("INSERT OR REPLACE INTO document_classifications(document_id,extraction_id,kind,confidence,reasons_json,fields_json,status,fingerprint,version) VALUES(?1,?2,?3,0.9,'[]',?4,'verified',?5,'1')", rusqlite::params![document_id, 1000 + document_id, kind, fields, format!("cfp-{document_id}")]).unwrap();
        db.execute("INSERT OR IGNORE INTO sales_requests(id,document_id,status,customer_name,external_number) VALUES(?1,?2,'draft',?3,?4)", rusqlite::params![request_id, document_id, customer, number]).unwrap();
        for (index, (name, article, quantity, unit)) in items.iter().enumerate() {
            db.execute("INSERT OR IGNORE INTO sales_request_items(request_id,ordinal,raw_description,name,article,quantity,unit,attributes_json,confidence) VALUES(?1,?2,?3,?3,?4,?5,?6,'{}',0.9)", rusqlite::params![request_id, (index + 1) as i64, name, article, quantity, unit]).unwrap();
        }
        db.execute("INSERT INTO sales_request_sources(request_id,message_id,extraction_id) VALUES(?1,?2,?3)", rusqlite::params![request_id, msg_id, 1000 + document_id]).unwrap();
    }

    fn seed_all(db: &Connection) -> i64 {
        seed_orgs(db);
        let account = acct("alex@example.test");
        // Verified mail links: 2 incoming + 2 outgoing; last contact outgoing 2026-02-06.
        seed_msg(db, &account, 1, "m-in-1", "client@buyer.test", at("2026-01-10", 10), "Запрос оборудования", "<in1@buyer.test>", "INBOX", Some(2));
        seed_msg(db, &account, 2, "m-out-1", "alex@example.test", at("2026-01-12", 10), "Re: Запрос оборудования", "<out1@example.test>", "Sent", Some(2));
        seed_msg(db, &account, 3, "m-in-2", "client@buyer.test", at("2026-02-05", 10), "Уточнение по заявке", "<in2@buyer.test>", "INBOX", Some(2));
        seed_msg(db, &account, 4, "m-out-2", "alex@example.test", at("2026-02-06", 10), "Re: Уточнение по заявке", "<out2@example.test>", "Sent", Some(2));
        // Invoice 101: 2 revisions + duplicate source must not be summed; latest total 150000 RUB.
        seed_msg(db, &account, 10, "m-inv-1", "alex@example.test", at("2026-01-15", 12), "Счёт 101", "<inv1@example.test>", "Sent", None);
        add_document(db, 10, "m-inv-1");
        insert_invoice(db, 1, "101", 1, 2, "2026-01-15", "RUB", 100000, "m-inv-1", 10, "Старый товар", "OLD", "1", "шт");
        insert_invoice(db, 1, "101", 2, 2, "2026-01-20", "RUB", 150000, "m-inv-1", 10, "Кран мостовой 5 т", "KR-5", "1", "шт");
        // Invoice 102 in USD: separate currency bucket.
        seed_msg(db, &account, 11, "m-inv-2", "alex@example.test", at("2026-02-01", 12), "Счёт 102", "<inv2@example.test>", "Sent", None);
        add_document(db, 11, "m-inv-2");
        insert_invoice(db, 2, "102", 3, 2, "2026-02-01", "USD", 5000, "m-inv-2", 11, "Электродвигатель 7.5 кВт", "ED-75", "2", "шт");
        // Offer in January.
        seed_msg(db, &account, 12, "m-offer-1", "alex@example.test", at("2026-01-25", 12), "КП 55", "<offer55@example.test>", "Sent", None);
        let offer_doc = add_document(db, 12, "m-offer-1");
        insert_sales_doc(db, 2, offer_doc, "commercial_offer", "m-offer-1", "Покупатель", "55", &[("Кран мостовой 5 т", "KR-5", "1", "шт")]);
        // Incoming request with no outgoing response -> open control question for org 2.
        seed_msg(db, &account, 13, "m-req-1", "client@buyer.test", at("2026-02-10", 12), "Заявка R-1", "<req1@buyer.test>", "INBOX", None);
        let req_doc = add_document(db, 13, "m-req-1");
        insert_sales_doc(db, 1, req_doc, "request", "m-req-1", "Покупатель", "R-1", &[("Кран мостовой 5 т", "KR-5", "1", "шт"), ("Кабель ВВГ 3x2.5", "CAB-1", "100", "м")]);
        // Save a local counterparty report for org 2 (AI disabled, no network).
        crate::counterparty::check_with_transport(db, 2, true, now(), &DummyTransport, None).unwrap();
        2
    }

    #[test]
    fn profile_aggregates_mail_commercial_interests_questions_report_and_quality() {
        let db = memory();
        let org = seed_all(&db);
        let profile = build_profile(&db, org, now()).unwrap();
        assert_eq!(profile["organization"]["manager"]["name"], "Иван Менеджер");
        assert_eq!(profile["organization"]["notesCount"], 1);
        assert_eq!(profile["mail"]["incomingCount"], 2);
        assert_eq!(profile["mail"]["outgoingCount"], 2);
        assert_eq!(profile["mail"]["totalMessages"], 4);
        assert_eq!(profile["mail"]["period"]["from"], "2026-01-10");
        assert_eq!(profile["mail"]["period"]["to"], "2026-02-06");
        assert_eq!(profile["mail"]["lastContact"]["subject"], "Re: Уточнение по заявке");
        assert_eq!(profile["mail"]["lastContact"]["direction"], "outgoing");
        assert_eq!(profile["mail"]["recentMessages"].as_array().unwrap().len(), 4);
        let invoices = &profile["commercial"]["issuedInvoices"];
        assert_eq!(invoices["count"], 2);
        assert_eq!(invoices["isRevenue"], false);
        assert_eq!(invoices["totalsByCurrency"]["RUB"]["count"], 1);
        assert_eq!(invoices["totalsByCurrency"]["RUB"]["totalMinor"], 150000, "revisions/duplicate source must not be summed");
        assert_eq!(invoices["totalsByCurrency"]["USD"]["count"], 1);
        assert_eq!(invoices["totalsByCurrency"]["USD"]["totalMinor"], 5000);
        assert_eq!(profile["commercial"]["commercialOffers"], 1);
        assert_eq!(profile["commercial"]["requests"], 1);
        assert_eq!(profile["commercial"]["activityPeriod"]["from"], "2026-01-20");
        let recent = profile["commercial"]["recentDocuments"].as_array().unwrap();
        assert!(recent.len() >= 3);
        let inv_doc = recent.iter().find(|d| d["reference"] == "invoice:1:101").unwrap();
        assert_eq!(inv_doc["document"]["attachmentId"], 10);
        assert!(inv_doc["message"]["login"].as_str().unwrap() == "alex@example.test");
        let interests = profile["interests"].as_array().unwrap();
        let crane = interests.iter().find(|i| i["name"] == "Кран мостовой 5 т").expect("crane item");
        assert_eq!(crane["occurrences"], 3, "invoice, request and offer positions deduplicated into one interest");
        assert!(crane["sourceRefs"].as_array().unwrap().iter().any(|r| r == "invoice:1:101"));
        assert!(crane["sourceRefs"].as_array().unwrap().iter().any(|r| r == "sales_request:1"));
        assert!(interests.iter().any(|i| i["name"] == "Электродвигатель 7.5 кВт"));
        assert!(!interests.iter().any(|i| i["name"] == "Старый товар"), "old invoice revision item excluded");
        let cats = profile["interestCategories"].as_array().unwrap();
        assert!(cats.iter().any(|c| c["key"] == "crane") && cats.iter().any(|c| c["key"] == "electrical"));
        let questions = profile["openQuestions"].as_array().unwrap();
        // Unrelated later messages from the same organization do not
        // establish a response to either invoice or to the offer.
        assert_eq!(profile["openQuestionsCount"], 4);
        let keys: std::collections::BTreeSet<&str> = questions.iter().filter_map(|q| q["caseKey"].as_str()).collect();
        assert_eq!(keys, std::collections::BTreeSet::from([
            "request_no_response:sales_request:1",
            "invoice_reaction:invoice:1:101",
            "invoice_reaction:invoice:2:102",
            "open_discussion:offer:sales_request:2",
        ]));
        let request = questions.iter().find(|q| q["caseKey"] == "request_no_response:sales_request:1").unwrap();
        assert!(request["primaryMessage"]["login"].is_string());
        assert_eq!(profile["counterparty"]["hasReport"], true);
        assert!(profile["counterparty"]["reportId"].as_i64().is_some());
        assert!(profile["dataQuality"]["includedFacts"].as_i64().unwrap() >= 3);
        assert!(profile["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("подтверждённые связи")));
        // Empty organization profile remains explicit without inventing data.
        db.execute("INSERT INTO organizations(id,inn,name) VALUES(9,'500100732259','ООО Пустой')", []).unwrap();
        seed_msg(&db, &acct("alex@example.test"), 90, "m-unlinked", "stranger@example.test", at("2026-02-15", 10), "Чужое письмо", "<unlinked@example.test>", "INBOX", None);
        let empty = build_profile(&db, 9, now()).unwrap();
        assert_eq!(empty["mail"]["totalMessages"], 0, "unlinked mail is not counted");
        assert_eq!(empty["commercial"]["issuedInvoices"]["count"], 0);
        assert!(empty["interests"].as_array().unwrap().is_empty());
        assert!(empty["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("Подтверждённые товарные позиции")));
        assert_eq!(empty["counterparty"]["hasReport"], false);
    }

    #[test]
    fn statistics_use_same_direction_as_recent_messages() {
        let db=memory(); seed_orgs(&db);
        let account=acct("manager@example.test");
        seed_msg(&db,&account,1,"formatted","manager@example.test",1,"Formatted","<formatted>","Sent",Some(2));
        seed_msg(&db,&account,2,"fallback","manager@example.test",2,"Fallback","<fallback>","Sent",Some(2));
        seed_msg(&db,&account,3,"empty","secret@example.test",3,"Empty","<empty>","INBOX",Some(2));
        db.execute("UPDATE headers SET payload=json_set(payload,'$.address','Manager <manager@example.test>') WHERE uid=1",[]).unwrap();
        db.execute("UPDATE headers SET payload=json_set(payload,'$.address','') WHERE uid=2",[]).unwrap();
        db.execute("UPDATE headers SET payload=json_set(payload,'$.address','', '$.sender','') WHERE uid=3",[]).unwrap();
        let stats=mail_stats(&db,2).unwrap().value;
        assert_eq!(stats["totalMessages"],3);
        assert_eq!(stats["outgoingCount"],2);
        assert_eq!(stats["incomingCount"],0);
        assert_eq!(stats["unknownDirectionCount"],1);
        assert_eq!(stats["recentMessages"][0]["direction"],"unknown");
        assert_eq!(stats["recentMessages"][1]["direction"],"outgoing");
        assert_eq!(stats["recentMessages"][2]["direction"],"outgoing");
    }

    #[test]
    fn mail_stats_and_memory_share_verified_contact_membership() {
        let db=memory(); seed_orgs(&db);
        let account=acct("manager@example.test");
        seed_msg(&db,&account,1,"contact-only","secret@example.test",1,"Contact","<contact>","INBOX",None);
        seed_msg(&db,&account,2,"direct","other@example.test",2,"Direct","<direct>","INBOX",Some(2));
        seed_msg(&db,&account,3,"conflict","secret@example.test",3,"Conflict","<conflict>","INBOX",Some(1));
        assert_eq!(mail_stats(&db,2).unwrap().value["totalMessages"],2);
        assert_eq!(super::super::customer_memory::snapshot(&db,2).unwrap()["total"],2);
        db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(1,'direct')",[]).unwrap();
        assert_eq!(mail_stats(&db,2).unwrap().value["totalMessages"],1);
        assert_eq!(super::super::customer_memory::snapshot(&db,2).unwrap()["total"],1);
        db.execute("INSERT INTO crm_contact_org_exclusions(contact_id,organization_id) VALUES(1,2)",[]).unwrap();
        assert_eq!(mail_stats(&db,2).unwrap().value["totalMessages"],0);
        assert_eq!(super::super::customer_memory::snapshot(&db,2).unwrap()["total"],0);
    }

    #[test]
    fn memory_ignores_ambiguous_and_reassigned_sources() {
        let db=memory();seed_orgs(&db);
        let account=acct("manager@example.test");
        seed_msg(&db,&account,42,"memory-msg","secret@example.test",at("2026-02-01",10),"Таль","<memory-msg>","INBOX",Some(2));
        let hash:String=db.query_row("SELECT content_hash FROM mail_messages WHERE id='memory-msg'",[],|r|r.get(0)).unwrap();
        db.execute("INSERT INTO customer_memory(organization_id,message_id,inn,content_hash,version,date_utc,direction,subject,facts_json) VALUES(2,'memory-msg','7707083893',?1,1,1,'incoming','Таль',?2)",rusqlite::params![hash,json!([{"kind":"equipment","quote":"Нужна таль"}]).to_string()]).unwrap();
        let state=super::super::customer_memory::snapshot(&db,2).unwrap();
        assert_eq!(state["processed"],1);
        assert_eq!(state["sources"][0]["facts"][0]["quote"],"Нужна таль");
        db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(1,'memory-msg')",[]).unwrap();
        let state=super::super::customer_memory::snapshot(&db,2).unwrap();
        assert_eq!(state["processed"],0);
        assert!(state["sources"].as_array().unwrap().is_empty());
        db.execute("DELETE FROM organization_messages WHERE organization_id=2 AND message_id='memory-msg'",[]).unwrap();
        assert_eq!(super::super::customer_memory::snapshot(&db,2).unwrap()["processed"],0);
    }

    #[test]
    fn ai_input_projects_payments_without_bank_evidence() {
        let profile = json!({"commercial":{"paymentSummary":{"invoiceCount":2,"totalsByCurrency":{"RUB":{"issuedMinor":30000,"receivedMinor":10000,"matchedInvoiceCount":1}},"recentInvoices":[{"number":"42","date":"2026-02-01","currency":"RUB","totalMinor":10000,"payment":{"state":"paid","receivedMinor":10000,"payments":[{"bankNumber":"PRIVATE_BANK_NUMBER"}]}}]}},"interests":[{"name":"Таль","lastSeen":"2026-02-01"}]});
        let input = ai_input(&profile);
        assert_eq!(input["commercial"]["paymentSummary"]["totalsByCurrency"]["RUB"]["receivedMinor"], 10000);
        assert_eq!(input["commercial"]["paymentSummary"]["recentInvoices"][0]["state"], "paid");
        assert_eq!(input["interests"][0]["lastSeen"], "2026-02-01");
        assert!(!input.to_string().contains("PRIVATE_BANK_NUMBER"));
        assert!(ai_input(&json!({"commercial":{"paymentSummary":{"error":"unavailable"}}}))["commercial"]["paymentSummary"].is_null());
    }

    #[test]
    fn ai_summary_is_explicit_limited_and_never_changes_manager_notes_or_control() {
        let db = memory();
        let org = seed_all(&db);
        // AI disabled: explicit call fails and sends nothing; profile still works offline.
        assert!(ai_summary_with_transport(&db, org, false, now(), &DummyTransport, None).unwrap_err().contains("отключены"));
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-enabled','true')", []).unwrap();
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-provider','mock')", []).unwrap();
        let before_cases: i64 = db.query_row("SELECT count(*) FROM control_cases", [], |r| r.get(0)).unwrap();
        let before_note: String = db.query_row("SELECT body FROM crm_notes WHERE entity_type='organization' AND entity_id=?1", [org], |r| r.get(0)).unwrap();
        let before_manager: Option<i64> = db.query_row("SELECT manager_id FROM organizations WHERE id=?1", [org], |r| r.get(0)).unwrap();
        let result = ai_summary_with_transport(&db, org, false, now(), &DummyTransport, None).unwrap();
        assert_eq!(result["report"]["provider"], "mock");
        assert_eq!(result["report"]["canAutoSend"], false);
        assert_eq!(result["report"]["canAutoChange"], false);
        assert_eq!(result["report"]["webSearchUsed"], false);
        let inner = &result["report"]["report"];
        assert!(!inner["facts"].as_array().unwrap().is_empty());
        assert!(!inner["hypotheses"].as_array().unwrap().is_empty());
        assert!(!inner["recommendations"].as_array().unwrap().is_empty());
        let input = &result["input"];
        assert!(input["recentMessages"].as_array().unwrap().len() <= 6);
        assert!(input["interests"].as_array().unwrap().len() <= 8);
        assert!(input["openQuestions"].as_array().unwrap().len() <= 8);
        assert!(input["customerKind"]["source"].is_string());
        let serialized = input.to_string();
        assert!(!serialized.contains("Секретная заметка"), "notes must not be sent to AI");
        assert!(!serialized.contains("secret@example.test"));
        assert!(!serialized.contains("Секретный Контакт"));
        assert!(!serialized.contains("+79990000000"));
        assert!(!serialized.contains("notes"));
        let after_cases: i64 = db.query_row("SELECT count(*) FROM control_cases", [], |r| r.get(0)).unwrap();
        let after_note: String = db.query_row("SELECT body FROM crm_notes WHERE entity_type='organization' AND entity_id=?1", [org], |r| r.get(0)).unwrap();
        let after_manager: Option<i64> = db.query_row("SELECT manager_id FROM organizations WHERE id=?1", [org], |r| r.get(0)).unwrap();
        assert_eq!(before_cases, after_cases);
        assert_eq!(before_note, after_note);
        assert_eq!(before_manager, after_manager);
        assert_eq!(db.query_row("SELECT count(*) FROM outgoing_operations", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}
