//! Stage 9.2: invoice/request follow-up control built over the canonical
//! commercial read-model, existing CRM links and mail thread/document IDs.
//! No parallel commercial catalog or CRM is created here.
use crate::commercial::{canonical_invoices, canonical_sales, date_from_unix_utc, date_to_unix_utc};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct ControlFilter {
    pub tab: Option<String>,
    pub status: Option<String>,
    pub account_key: Option<String>,
    pub manager_id: Option<i64>,
    pub manager_names: Option<Vec<String>>,
    pub manager_ids: Option<Vec<i64>>,
    pub count_only: bool,
    pub include_mail_markers: bool,
    pub refresh: bool,
    pub organization_id: Option<i64>,
    pub currency: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub query: Option<String>,
    pub sort: Option<String>,
}

#[derive(Clone)]
struct OrgInfo {
    id: i64,
    inn: String,
    name: Option<String>,
    manager_id: Option<i64>,
    manager_name: Option<String>,
    active: bool,
}

#[derive(Clone)]
struct OrgCatalog {
    by_id: BTreeMap<i64, OrgInfo>,
    by_inn: BTreeMap<String, i64>,
    email_orgs: BTreeMap<String, BTreeSet<i64>>,
}

fn account_login(account_key: &str) -> Option<String> {
    serde_json::from_str::<Value>(account_key).ok().and_then(|v| v.get(2).and_then(|x| x.as_str()).map(str::to_string))
}

fn load_org_catalog(db: &Connection) -> Result<OrgCatalog, String> {
    let mut by_id = BTreeMap::new();
    let mut by_inn = BTreeMap::new();
    let mut stmt = db.prepare(
        "SELECT o.id,o.inn,o.name,CASE WHEN o.archived_at IS NULL AND o.merged_into_id IS NULL AND o.inn<>'0000000000' AND NOT EXISTS(SELECT 1 FROM own_organizations own WHERE own.organization_id=o.id) AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id) THEN m.id END,CASE WHEN o.archived_at IS NULL AND o.merged_into_id IS NULL AND o.inn<>'0000000000' AND NOT EXISTS(SELECT 1 FROM own_organizations own WHERE own.organization_id=o.id) AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id) THEN m.name END,coalesce(o.archived_at,0),coalesce(o.merged_into_id,0)
         FROM organizations o LEFT JOIN crm_managers m ON m.id=o.manager_id AND m.active=1 ORDER BY o.name,o.id",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((
        r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?,
        r.get::<_, Option<i64>>(3)?, r.get::<_, Option<String>>(4)?,
        r.get::<_, i64>(5)?, r.get::<_, i64>(6)?,
    ))).map_err(|e| e.to_string())?;
    for row in rows {
        let (id, inn, name, manager_id, manager_name, archived_at, merged_into_id) = row.map_err(|e| e.to_string())?;
        let active = archived_at == 0 && merged_into_id == 0;
        if active && inn != "0000000000" { by_inn.entry(inn.clone()).or_insert(id); }
        by_id.insert(id, OrgInfo { id, inn, name, manager_id, manager_name, active });
    }
    let mut email_orgs: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    if let Ok(mut stmt) = db.prepare(
        "SELECT lower(trim(coalesce(e.email,c.email))),v.organization_id
         FROM crm_verified_contact_links v JOIN contacts c ON c.id=v.contact_id
         LEFT JOIN crm_contact_emails e ON e.contact_id=c.id
         WHERE coalesce(c.archived_at,0)=0 AND coalesce(c.merged_into_id,0)=0",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
            for row in rows.flatten() {
                if !row.0.is_empty() { email_orgs.entry(row.0).or_default().insert(row.1); }
            }
        }
    }
    Ok(OrgCatalog { by_id, by_inn, email_orgs })
}

#[derive(Clone)]
struct Msg {
    message_id: String,
    account_key: String,
    login: String,
    local_id: Option<i64>,
    folder: String,
    validity: i64,
    uid: i64,
    date_utc: i64,
    subject: String,
    sender: String,
    address: String,
    preview: String,
    header: Value,
    direction: String,
    outgoing: bool,
    incoming: bool,
}

impl Msg {
    fn public(&self) -> Value {
        json!({"login": self.login, "header": self.header, "direction": self.direction, "dateUtc": self.date_utc, "messageId": self.message_id})
    }
}

fn load_messages(db: &Connection, ids: &BTreeSet<String>) -> Result<BTreeMap<String, Msg>, String> {
    let mut out: BTreeMap<String, Msg> = BTreeMap::new();
    if ids.is_empty() { return Ok(out); }
    let all: Vec<&str> = ids.iter().map(|s| s.as_str()).collect();
    for chunk in all.chunks(200) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT l.message_id,l.account,l.folder,l.validity,l.uid,lm.id,coalesce(h.date_utc,lm.date_utc,0),coalesce(lh.payload,h.payload),lm.local_folder
             FROM mail_locations l
             LEFT JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid
             LEFT JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid
             LEFT JOIN local_headers lh ON lh.id=lm.id
             WHERE l.message_id IN ({placeholders})
             ORDER BY coalesce(h.date_utc,lm.date_utc,0) DESC, l.rowid DESC"
        );
        let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params_from_iter(chunk.iter().copied()), |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?, r.get::<_, Option<i64>>(5)?, r.get::<_, i64>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<String>>(8)?,
        ))).map_err(|e| e.to_string())?;
        for row in rows {
            let (message_id, account_key, folder, validity, uid, local_id, mut date_utc, payload, local_folder) = row.map_err(|e| e.to_string())?;
            let payload_value: Option<Value> = payload.as_deref().and_then(|raw| serde_json::from_str::<Value>(raw).ok());
            let has_header = payload_value.is_some();
            if let Some(existing) = out.get(&message_id) {
                if !has_header { continue; }
                if existing.header.get("subject").is_some() && existing.local_id.is_some() { continue; }
            }
            let header_obj = match payload_value.unwrap_or_else(|| json!({})) {
                Value::Object(map) => map,
                _ => serde_json::Map::new(),
            };
            let text = |key: &str| header_obj.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let subject = text("subject");
            let sender = text("sender");
            let address = text("address");
            let preview = text("preview");
            let message_id_header = text("message_id");
            let login = account_login(&account_key).unwrap_or_default();
            if date_utc == 0 {
                let date_text = text("date");
                if let Ok(parsed) = mailparse::dateparse(&date_text) { date_utc = parsed; }
            }
            let mut participants = crate::parse_participant_addresses(&address);
            if participants.is_empty() { participants = crate::parse_participant_addresses(&sender); }
            let outgoing = !login.is_empty() && participants.iter().any(|p| p.eq_ignore_ascii_case(&login));
            let direction = if outgoing { "outgoing" } else if !participants.is_empty() { "incoming" } else { "unknown" };
            let mut header = Value::Object(header_obj);
            if let Some(obj) = header.as_object_mut() {
                obj.insert("local_id".into(), json!(local_id));
                obj.insert("local_folder".into(), json!(local_folder.as_deref().unwrap_or(&folder)));
                obj.insert("folder".into(), json!(folder));
                obj.insert("validity".into(), json!(validity));
                obj.insert("uid".into(), json!(uid));
                obj.insert("message_id".into(), json!(message_id_header));
                if !obj.contains_key("account") { obj.insert("account".into(), json!(login)); }
            }
            out.insert(message_id.clone(), Msg {
                message_id, account_key, login, local_id, folder, validity, uid, date_utc,
                subject, sender, address, preview, header, direction: direction.to_string(), outgoing,
                incoming: direction == "incoming",
            });
        }
    }
    Ok(out)
}

struct Dsu { parent: HashMap<String, String> }
impl Dsu {
    fn new() -> Self { Self { parent: HashMap::new() } }
    fn add(&mut self, id: &str) {
        self.parent.entry(id.to_string()).or_insert_with(|| id.to_string());
    }
    fn find(&mut self, id: &str) -> String {
        self.add(id);
        let parent = self.parent.get(id).cloned().unwrap_or_else(|| id.to_string());
        if parent == id { return parent; }
        let root = self.find(&parent);
        self.parent.insert(id.to_string(), root.clone());
        root
    }
    fn union(&mut self, a: &str, b: &str) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb { self.parent.insert(rb, ra); }
    }
    fn components(mut self) -> BTreeMap<String, BTreeSet<String>> {
        let nodes: Vec<String> = self.parent.keys().cloned().collect();
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for node in nodes {
            let root = self.find(&node);
            out.entry(root).or_default().insert(node);
        }
        out
    }
}

fn build_thread_dsu(db: &Connection, seed_ids: &BTreeSet<String>, fact_source_groups: &[Vec<String>]) -> Result<Dsu, String> {
    let mut dsu = Dsu::new();
    for id in seed_ids { dsu.add(id); }
    for group in fact_source_groups {
        for id in group { dsu.add(id); }
        if let Some(first) = group.first() {
            for id in group.iter().skip(1) { dsu.union(first, id); }
        }
    }
    let mut seed_keys: BTreeSet<(String, String)> = BTreeSet::new();
    let all: Vec<&str> = seed_ids.iter().map(|s| s.as_str()).collect();
    for chunk in all.chunks(200) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT DISTINCT k.account,k.thread_key FROM mail_locations l
             JOIN mail_thread_keys k ON k.account=l.account AND k.folder=l.folder AND k.validity=l.validity AND k.uid=l.uid
             WHERE l.message_id IN ({placeholders})"
        );
        let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params_from_iter(chunk.iter().copied()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
        for row in rows { seed_keys.insert(row.map_err(|e| e.to_string())?); }
    }
    for (account, key) in seed_keys {
        let mut stmt = db.prepare(
            "SELECT DISTINCT l.message_id FROM mail_thread_keys k
             JOIN mail_locations l ON l.account=k.account AND l.folder=k.folder AND l.validity=k.validity AND l.uid=k.uid
             WHERE k.account=?1 AND k.thread_key=?2",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![account, key], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        let members: Vec<String> = rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        for member in &members { dsu.add(member); }
        if let Some(first) = members.first() {
            for member in members.iter().skip(1) { dsu.union(first, member); }
        }
    }
    Ok(dsu)
}

fn verified_orgs_for_messages(db: &Connection, msgs: &BTreeMap<String, Msg>, catalog: &OrgCatalog) -> Result<BTreeMap<String, BTreeSet<i64>>, String> {
    let mut out: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    let ids: Vec<&str> = msgs.keys().map(|s| s.as_str()).collect();
    for chunk in ids.chunks(200) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT message_id,organization_id FROM crm_verified_message_links WHERE message_id IN ({placeholders})");
        if let Ok(mut stmt) = db.prepare(&sql) {
            if let Ok(rows) = stmt.query_map(params_from_iter(chunk.iter().copied()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
                for row in rows.flatten() { out.entry(row.0).or_default().insert(row.1); }
            }
        }
    }
    let local_ids: Vec<i64> = msgs.values().filter_map(|m| m.local_id).collect();
    let mut local_orgs: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    let local_refs: Vec<i64> = local_ids.clone();
    for chunk in local_refs.chunks(200) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT local_id,organization_id FROM crm_verified_mail_links WHERE local_id IN ({placeholders})");
        if let Ok(mut stmt) = db.prepare(&sql) {
            if let Ok(rows) = stmt.query_map(params_from_iter(chunk.iter().copied()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))) {
                for row in rows.flatten() { local_orgs.entry(row.0).or_default().insert(row.1); }
            }
        }
    }
    for msg in msgs.values() {
        let entry = out.entry(msg.message_id.clone()).or_default();
        if let Some(local_id) = msg.local_id {
            if let Some(orgs) = local_orgs.get(&local_id) { entry.extend(orgs.iter().copied()); }
        }
        let mut addresses = crate::parse_participant_addresses(&msg.address);
        if addresses.is_empty() { addresses = crate::parse_participant_addresses(&msg.sender); }
        for address in addresses {
            if let Some(orgs) = catalog.email_orgs.get(&address.to_lowercase()) {
                entry.extend(orgs.iter().copied());
            }
        }
    }
    Ok(out.into_iter().filter(|(_, v)| !v.is_empty()).collect())
}

fn org_linked_message_ids(db: &Connection, org_id: i64, min_date: i64) -> Result<BTreeSet<String>, String> {
    let mut stmt = db.prepare(
        "SELECT x.message_id,MAX(x.d) md FROM (
           SELECT l.message_id,coalesce(h.date_utc,lm.date_utc,0) d
           FROM mail_locations l
           LEFT JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid
           LEFT JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid
           WHERE l.message_id IN (SELECT message_id FROM crm_verified_message_links WHERE organization_id=?1)
           UNION ALL
           SELECT l.message_id,coalesce(h.date_utc,lm.date_utc,0) d
           FROM crm_verified_mail_links v
           JOIN local_mail lm0 ON lm0.id=v.local_id
           JOIN mail_locations l ON l.account=lm0.account AND l.folder=lm0.folder AND l.validity=lm0.validity AND l.uid=lm0.uid
           LEFT JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid
           LEFT JOIN headers h ON h.account=l.account AND h.folder=l.folder AND h.validity=l.validity AND h.uid=l.uid
           WHERE v.organization_id=?1
         ) x WHERE x.d>=?2 GROUP BY x.message_id ORDER BY md DESC LIMIT 300",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![org_id, min_date], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
    rows.collect::<Result<BTreeSet<_>, _>>().map_err(|e| e.to_string())
}

#[derive(Clone)]
struct FactDoc {
    kind: String,
    reference: String,
    document_type: String,
    date_utc: i64,
    date_text: Option<String>,
    org_id: Option<i64>,
    org_link_status: String,
    candidate_orgs: BTreeSet<i64>,
    source_messages: Vec<String>,
    account_keys: BTreeSet<String>,
    currency: Option<String>,
    total_minor: i64,
    invoice_id: Option<i64>,
    document_id: Option<i64>,
    latest_revision: Option<i64>,
    number: Option<String>,
    party_name: Option<String>,
    due_date: Option<String>,
    direction: String,
    followup_of: Option<String>,
    followup_requirements: Vec<String>,
}

fn invoice_fact_docs(invoice_facts: &[Value]) -> Vec<FactDoc> {
    let mut out = Vec::new();
    for fact in invoice_facts {
        if fact.get("included").and_then(|v| v.as_bool()) != Some(true) { continue; }
        if fact.get("documentType").and_then(|v| v.as_str()) != Some("payment_invoice") { continue; }
        if fact.get("direction").and_then(|v| v.as_str()) != Some("outgoing_confirmed") { continue; }
        let date_utc = fact.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0);
        let date_text = fact.get("invoiceDate").and_then(|v| v.as_str()).map(str::to_string);
        let source_messages = fact.get("sourceMessages").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let account_keys: BTreeSet<String> = fact.get("accountKey").and_then(|v| v.as_str()).map(|s| s.to_string()).into_iter().collect();
        let org_id = fact.pointer("/buyer/id").and_then(|v| v.as_i64());
        out.push(FactDoc {
            kind: "invoice".into(),
            reference: fact.get("reference").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            document_type: "payment_invoice".into(),
            date_utc,
            date_text,
            org_id,
            org_link_status: if org_id.is_some() { "known".into() } else { "unlinked".into() },
            candidate_orgs: BTreeSet::new(),
            source_messages,
            account_keys,
            currency: fact.get("currency").and_then(|v| v.as_str()).map(str::to_string),
            total_minor: fact.get("totalMinor").and_then(|v| v.as_i64()).unwrap_or(0),
            invoice_id: fact.get("invoiceId").and_then(|v| v.as_i64()),
            document_id: None,
            latest_revision: fact.get("latestRevisionId").and_then(|v| v.as_i64()),
            number: fact.get("number").and_then(|v| v.as_str()).map(str::to_string),
            party_name: fact.pointer("/buyer/name").and_then(|v| v.as_str()).map(str::to_string),
            due_date: None,
            direction: "outgoing_confirmed".into(),
            followup_of: None,
            followup_requirements: Vec::new(),
        });
    }
    out
}

fn sales_fact_docs(sales_facts: &[Value], catalog: &OrgCatalog) -> Vec<FactDoc> {
    let mut out = Vec::new();
    for fact in sales_facts {
        if fact.get("included").and_then(|v| v.as_bool()) != Some(true) { continue; }
        let doc_type = fact.get("documentType").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !matches!(doc_type.as_str(), "request" | "commercial_offer" | "contract" | "specification") { continue; }
        let direction = fact.get("direction").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if direction != "incoming" && direction != "outgoing_confirmed" { continue; }
        let date_utc = fact.get("dateUtc").and_then(|v| v.as_i64()).unwrap_or(0);
        let source_messages: Vec<String> = fact.get("sourceMessages").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let account_keys: BTreeSet<String> = fact.get("accountKeys").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let mut org_ids: BTreeSet<i64> = BTreeSet::new();
        if let Some(fields) = fact.get("fields").and_then(|v| v.as_array()) {
            for field in fields {
                if !matches!(field.get("field").and_then(|v| v.as_str()), Some("inn" | "inns")) { continue; }
                if let Some(value) = field.get("value").and_then(|v| v.as_str()) {
                    for digits in value.split(',').map(str::trim) {
                        if let Some(id) = catalog.by_inn.get(digits) { org_ids.insert(*id); }
                    }
                }
            }
        }
        let (org_id, status) = if org_ids.len() == 1 {
            (org_ids.iter().next().copied(), "known")
        } else if org_ids.len() > 1 {
            (None, "ambiguous")
        } else {
            (None, "unlinked")
        };
        out.push(FactDoc {
            kind: if doc_type == "request" { "request".into() } else { "sales".into() },
            reference: fact.get("reference").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            document_type: doc_type,
            date_utc,
            date_text: if date_utc > 0 { Some(date_from_unix_utc(date_utc)) } else { None },
            org_id,
            org_link_status: status.into(),
            candidate_orgs: if org_ids.len() > 1 { org_ids } else { BTreeSet::new() },
            source_messages,
            account_keys,
            currency: None,
            total_minor: 0,
            invoice_id: None,
            document_id: fact.get("documentId").and_then(|v| v.as_i64()),
            latest_revision: None,
            number: fact.get("externalNumber").and_then(|v| v.as_str()).map(str::to_string),
            party_name: fact.get("customerName").and_then(|v| v.as_str()).map(str::to_string),
            due_date: fact.get("requestedDeliveryDate").and_then(|v| v.as_str()).map(str::to_string),
            direction,
            followup_of: None,
            followup_requirements: Vec::new(),
        });
    }
    out
}

#[derive(Clone)]
struct ConfirmedInvoice {
    reference: String,
    number: Option<String>,
    currency: String,
    total_minor: i64,
    invoice_date: Option<String>,
    date_utc: i64,
}

fn doc_signature(fact: &FactDoc) -> String {
    format!("{}|{}|{}|{}|{}|{}", fact.reference, fact.document_type, fact.date_utc, fact.latest_revision.unwrap_or(0), fact.currency.clone().unwrap_or_default(), fact.total_minor)
}

fn msg_signature(msg: Option<&Msg>) -> String {
    msg.map(|m| format!("{}:{}:{}", m.message_id, m.date_utc, m.direction)).unwrap_or_default()
}

fn latest_of<'a>(msgs: &[&'a Msg]) -> Option<&'a Msg> {
    msgs.iter().copied().max_by(|a, b| a.date_utc.cmp(&b.date_utc).then_with(|| a.message_id.cmp(&b.message_id)))
}

fn scope_messages<'a>(ids: &[String], messages: &'a BTreeMap<String, Msg>) -> Vec<&'a Msg> {
    let mut out: Vec<&Msg> = ids.iter().filter_map(|id| messages.get(id)).collect();
    out.sort_by(|a, b| a.date_utc.cmp(&b.date_utc).then_with(|| a.message_id.cmp(&b.message_id)));
    out
}

fn combine_message_ids(a: &BTreeSet<String>, b: &BTreeSet<String>) -> Vec<String> {
    let mut set = a.clone();
    set.extend(b.iter().cloned());
    set.into_iter().collect()
}

// References contains the entire conversation history, not a list of
// requests answered by this message. Prefer the explicit immediate parent;
// use only the last References entry when In-Reply-To is absent.
pub(super) fn reply_parent(in_reply_to: &str, references: &str) -> Option<String> {
    let explicit = crate::thread_ids(in_reply_to);
    if explicit.len() == 1 { return explicit.into_iter().next(); }
    if !in_reply_to.trim().is_empty() { return None; }
    crate::thread_ids(references).pop()
}

fn header_text<'a>(msg: &'a Msg, field: &str) -> &'a str {
    msg.header.get(field).and_then(Value::as_str).unwrap_or("")
}

fn header_addresses(msg: &Msg, fields: &[&str]) -> Vec<String> {
    let mut result = Vec::new();
    for field in fields {
        match msg.header.get(*field) {
            Some(Value::Array(values)) => {
                for value in values.iter().filter_map(Value::as_str) {
                    result.extend(crate::parse_participant_addresses(value));
                }
            }
            Some(Value::String(value)) => result.extend(crate::parse_participant_addresses(value)),
            _ => {}
        }
    }
    result
}

fn sender_addresses(msg: &Msg) -> Vec<String> {
    let mut result = crate::parse_participant_addresses(&msg.address);
    if result.is_empty() { result = crate::parse_participant_addresses(&msg.sender); }
    result
}

fn addresses_overlap(a: &[String], b: &[String]) -> bool {
    a.iter().any(|left| b.iter().any(|right| left.eq_ignore_ascii_case(right)))
}

fn directly_replies_to(reply: &Msg, source: &Msg) -> bool {
    if reply.message_id == source.message_id || reply.account_key != source.account_key
        || reply.account_key.is_empty() || source.date_utc <= 0 || reply.date_utc <= source.date_utc {
        return false;
    }
    let Some(parent) = reply_parent(header_text(reply, "in_reply_to"), header_text(reply, "references")) else { return false; };
    let ids = crate::thread_ids(header_text(source, "message_id"));
    if ids.len() != 1 || ids[0] != parent { return false; }
    // Old cached envelopes may lack To/Cc. Do not invent recipients; when
    // present, a conflicting participant invalidates even a matching parent.
    if reply.outgoing && source.incoming {
        let recipients = header_addresses(reply, &["to", "cc"]);
        let mut senders = sender_addresses(source);
        senders.extend(header_addresses(source, &["reply_to"]));
        if !recipients.is_empty() && !addresses_overlap(&recipients, &senders) { return false; }
    } else if reply.incoming && source.outgoing {
        let recipients = header_addresses(source, &["to", "cc"]);
        if !recipients.is_empty() && !addresses_overlap(&recipients, &sender_addresses(reply)) { return false; }
    } else if reply.incoming && source.incoming {
        if !addresses_overlap(&sender_addresses(reply), &sender_addresses(source)) { return false; }
    }
    true
}

// A proposal-to-request association is evidence of a commercial offer in
// response to a request, never proof of fulfillment, payment or a sale.
// Reuse the cached envelope reader and exact parent matcher rather than
// scanning raw MIME or introducing a second thread identity system.
pub(super) fn proposal_request_links(db: &Connection, facts: &[&Value]) -> Result<Vec<Value>, String> {
    fn source_ids(fact: &Value) -> impl Iterator<Item = &str> {
        fact["sourceMessages"].as_array().into_iter().flatten().filter_map(Value::as_str)
    }
    let is_request=|fact: &Value| fact["included"]==true && fact["documentType"]=="request" && fact["direction"]=="incoming";
    let is_proposal=|fact: &Value| fact["included"]==true && fact["direction"]=="outgoing_confirmed"
        && matches!(fact["documentType"].as_str(),Some("payment_invoice"|"commercial_offer"));
    if !facts.iter().any(|f|is_request(f)) || !facts.iter().any(|f|is_proposal(f)) { return Ok(Vec::new()); }
    let ids:BTreeSet<String>=facts.iter().copied().filter(|f|is_request(f)||is_proposal(f))
        .flat_map(source_ids).map(str::to_string).collect();
    let messages=load_messages(db,&ids)?;
    // Index every eligible source, including unknown organizations. Never
    // remove ambiguous competing requests merely because a UI filter hides them.
    let mut by_parent:BTreeMap<(String,String),Vec<(&Value,&Msg)>>=BTreeMap::new();
    for fact in facts.iter().copied().filter(|f|is_request(f)) {
        for msg in source_ids(fact).filter_map(|id|messages.get(id)).filter(|m|m.incoming && !m.login.is_empty()) {
            let ids=crate::thread_ids(header_text(msg,"message_id"));
            if ids.len()!=1 {continue;}
            by_parent.entry((msg.account_key.clone(),ids[0].clone())).or_default().push((fact,msg));
        }
    }
    let mut links=Vec::new();
    for offer in facts.iter().copied().filter(|f|is_proposal(f)) {
        let Some(reference)=offer["reference"].as_str().filter(|s|!s.is_empty()) else {continue;};
        let Some(buyer)=offer["organizationId"].as_i64() else {continue;};
        let mut matched:BTreeMap<String,(&Msg,&Msg)>=BTreeMap::new();
        let mut ambiguous=false;
        for sent in source_ids(offer).filter_map(|id|messages.get(id)).filter(|m|m.outgoing) {
            let Some(parent)=reply_parent(header_text(sent,"in_reply_to"),header_text(sent,"references")) else {continue;};
            let Some(candidates)=by_parent.get(&(sent.account_key.clone(),parent)) else {continue;};
            // Two different requests (or different source messages sharing a
            // Message-ID) cannot be resolved just by choosing the newest one.
            if candidates.len()!=1 {ambiguous=true;break;}
            let (request,original)=candidates[0];
            let Some(request_reference)=request["reference"].as_str().filter(|s|!s.is_empty()) else {ambiguous=true;break;};
            let mut allowed=sender_addresses(original);
            allowed.extend(header_addresses(original,&["reply_to"]));
            if request["organizationId"].as_i64()!=Some(buyer)
                || !directly_replies_to(sent,original)
                || !addresses_overlap(&header_addresses(sent,&["to","cc"]),&allowed) {
                ambiguous=true;break;
            }
            matched.entry(request_reference.to_string()).or_insert((original,sent));
        }
        // One request can have several offers; an offer with evidence for
        // multiple independent requests remains unassigned.
        if ambiguous || matched.len()!=1 {continue;}
        let Some((request_reference,(original,sent)))=matched.into_iter().next() else {continue;};
        links.push(json!({
            "requestReference":request_reference,
            "proposalReference":reference,
            "requestMessageId":original.message_id,
            "proposalMessageId":sent.message_id,
            "sentAt":sent.date_utc,
            "accountKey":sent.account_key,
            "organizationId":buyer,
            "evidence":"direct_reply_same_account_recipient_and_buyer",
        }));
    }
    Ok(links)
}

fn replies_to_fact(reply: &Msg, fact: &FactDoc, messages: &BTreeMap<String, Msg>) -> bool {
    fact.source_messages.iter().filter_map(|id| messages.get(id)).any(|source| directly_replies_to(reply, source))
}

// Organization membership and thread components only discover candidates;
// neither alone establishes that a specific request or invoice was answered.
fn related_fact_messages<'a>(fact: &FactDoc, candidate_ids: &[String], messages: &'a BTreeMap<String, Msg>) -> Vec<&'a Msg> {
    let ids: Vec<String> = candidate_ids.iter().filter(|id| {
        fact.source_messages.contains(id) || messages.get(*id).is_some_and(|msg| replies_to_fact(msg, fact, messages))
    }).cloned().collect();
    scope_messages(&ids, messages)
}

fn priority_for(kind: &str, days: i64, due_date: Option<&str>, now: i64) -> (Value, String) {
    let due_utc = due_date.and_then(date_to_unix_utc).map(|d| d + 86_399);
    let due_state = match due_utc {
        Some(due) if due < now => "overdue",
        Some(due) if due <= now + 3 * 86_400 => "soon",
        Some(_) => "scheduled",
        None => "none",
    };
    let mut score = if days >= 30 { 4 } else if days >= 14 { 3 } else if days >= 7 { 2 } else if days >= 3 { 1 } else { 0 };
    let mut reasons = Vec::new();
    if days > 0 { reasons.push(format!("Событие {days} дн. назад")); } else { reasons.push("Событие менее суток назад или дата неизвестна".into()); }
    match due_state {
        "overdue" => { score += 3; reasons.push("Срок поставки прошёл".into()); }
        "soon" => { score += 1; reasons.push("Срок поставки в ближайшие 3 дня".into()); }
        _ => {}
    }
    let level = if kind == "invoice_reaction" {
        if days >= 14 || due_state == "overdue" { "high" } else if days >= 7 || due_state == "soon" { "medium" } else { "low" }
    } else if days >= 14 || due_state == "overdue" { "high" } else if days >= 7 || due_state == "soon" { "medium" } else { "low" };
    (json!({"level": level, "score": score, "reasons": reasons}), due_state.to_string())
}

fn case_documents(db: &Connection, facts: &[&FactDoc], messages: &BTreeMap<String, Msg>) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for fact in facts {
        if fact.kind == "invoice" {
            let Some(invoice_id) = fact.invoice_id else { continue; };
            let mut stmt = db.prepare(
                "SELECT d.id,a.id,a.filename,a.mime_type,s.message_id
                 FROM invoice_sources s JOIN invoice_revisions r ON r.id=s.revision_id
                 JOIN documents d ON d.attachment_id=s.attachment_id JOIN attachments a ON a.id=s.attachment_id
                 WHERE r.invoice_id=?1 ORDER BY s.id LIMIT 12",
            ).map_err(|e| e.to_string())?;
            let rows = stmt.query_map([invoice_id], |r| Ok((
                r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?,
            ))).map_err(|e| e.to_string())?;
            for row in rows {
                let (document_id, attachment_id, filename, mime, message_id) = row.map_err(|e| e.to_string())?;
                if !seen.insert(attachment_id) { continue; }
                let msg = messages.get(&message_id);
                let login = msg.map(|m| m.login.clone()).unwrap_or_default();
                out.push(json!({"documentId": document_id, "attachmentId": attachment_id, "filename": filename, "mimeType": mime, "messageId": message_id, "login": login, "header": msg.map(|m| m.header.clone())}));
            }
        } else if let Some(document_id) = fact.document_id {
            let row: Option<(i64, String, String)> = db.query_row(
                "SELECT a.id,a.filename,a.mime_type FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=?1",
                [document_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).optional().map_err(|e| e.to_string())?;
            if let Some((attachment_id, filename, mime)) = row {
                if seen.insert(attachment_id) {
                    let source = fact.source_messages.first().and_then(|id| messages.get(id));
                    out.push(json!({"documentId": document_id, "attachmentId": attachment_id, "filename": filename, "mimeType": mime, "messageId": source.map(|m| m.message_id.clone()), "login": source.map(|m| m.login.clone()).unwrap_or_default(), "header": source.map(|m| m.header.clone())}));
                }
            }
        }
        if out.len() >= 12 { break; }
    }
    Ok(out)
}

#[derive(Clone)]
struct Case {
    case_key: String,
    tab: String,
    case_type: String,
    title: String,
    reason_code: String,
    reason: String,
    base_date: Option<String>,
    date_utc: i64,
    due_date: Option<String>,
    days_waiting: i64,
    due_state: String,
    priority: Value,
    organization_id: Option<i64>,
    organization_name: Option<String>,
    organization_inn: Option<String>,
    link_status: String,
    organization_link_confirmed: bool,
    candidate_orgs: BTreeSet<i64>,
    candidate_decisions: BTreeMap<i64, String>,
    manager_id: Option<i64>,
    manager_name: Option<String>,
    confirmed_invoices: Vec<ConfirmedInvoice>,
    totals_by_currency: BTreeMap<String, i64>,
    event_fingerprint: String,
    stored_status: Option<String>,
    effective_status: String,
    reopened: bool,
    status_reason: Option<String>,
    snoozed_until: Option<i64>,
    note: Option<String>,
    primary_message: Option<Msg>,
    latest_message: Option<Msg>,
    conversation_message_count: usize,
    messages: Vec<Msg>,
    documents: Vec<Value>,
    account_keys: BTreeSet<String>,
    fact_reference: Option<String>,
    thread_key: Option<String>,
    source_fact_type: Option<String>,
}

impl Case {
    fn to_json(&self, catalog: &OrgCatalog) -> Value {
        let candidate_rows: Vec<Value> = self.candidate_orgs.iter().map(|id| {
            let org = catalog.by_id.get(id);
            json!({
                "organizationId": id,
                "organizationName": org.and_then(|o| o.name.clone()),
                "inn": org.map(|o| o.inn.clone()),
                "decision": self.candidate_decisions.get(id).cloned(),
            })
        }).collect();
        let messages: Vec<Value> = self.messages.iter().take(10).map(|m| m.public()).collect();
        let confirmed: Vec<Value> = self.confirmed_invoices.iter().map(|inv| json!({
            "reference": inv.reference, "number": inv.number, "currency": inv.currency,
            "totalMinor": inv.total_minor, "invoiceDate": inv.invoice_date, "dateUtc": inv.date_utc,
        })).collect();
        json!({
            "caseKey": self.case_key,
            "tab": self.tab,
            "type": self.case_type,
            "title": self.title,
            "reasonCode": self.reason_code,
            "reason": self.reason,
            "baseDate": self.base_date,
            "dateUtc": self.date_utc,
            "dueDate": self.due_date,
            "dueState": self.due_state,
            "daysWaiting": self.days_waiting,
            "priority": self.priority,
            "organizationId": self.organization_id,
            "organizationName": self.organization_name,
            "organizationInn": self.organization_inn,
            "organizationLinkStatus": self.link_status,
            "organizationLinkConfirmed": self.organization_link_confirmed,
            "organizationCandidates": candidate_rows,
            "managerId": self.manager_id,
            "managerName": self.manager_name,
            "confirmedInvoices": confirmed,
            "totalsByCurrency": self.totals_by_currency,
            "amountUnit": "integer_minor_units",
            "isRevenue": false,
            "eventFingerprint": self.event_fingerprint,
            "status": self.effective_status,
            "storedStatus": self.stored_status,
            "reopened": self.reopened,
            "statusReason": self.status_reason,
            "snoozedUntil": self.snoozed_until,
            "note": self.note,
            "primaryMessage": self.primary_message.as_ref().map(Msg::public),
            "latestMessage": self.latest_message.as_ref().map(Msg::public),
            "conversation": {
                "threadKey": self.thread_key,
                "messageCount": self.conversation_message_count,
                "latestMessage": self.latest_message.as_ref().map(Msg::public),
            },
            "messages": messages,
            "documents": self.documents,
            "accountKeys": self.account_keys,
            "factReference": self.fact_reference,
            "sourceFactType": self.source_fact_type,
            "paymentStatusKnown": false,
            "noteDisclaimer": "Отсутствие ответа клиента не означает отсутствие оплаты; выставленный счёт не является выручкой.",
        })
    }
}

fn fingerprint(parts: &[String]) -> String {
    crate::ocr::sha256_hex(parts.join("\n").as_bytes())
}

// The local SMTP journal is authoritative before IMAP has a Sent copy.
// Match confirmed replies by account, message reference and original sender.
// Read only the header prefix, never decode MIME attachments here.
fn confirmed_local_request_replies(db: &Connection, facts: &[FactDoc], messages: &BTreeMap<String, Msg>) -> Result<BTreeSet<String>, String> {
    use mailparse::MailHeaderMap;
    let mut targets: BTreeMap<(String, String), Vec<(&str, i64, Vec<String>)>> = BTreeMap::new();
    let mut earliest = i64::MAX;
    for fact in facts.iter().filter(|f| f.kind == "request" && f.direction == "incoming") {
        for msg in fact.source_messages.iter().filter_map(|id| messages.get(id)).filter(|m| m.incoming) {
            let date = if msg.date_utc > 0 { msg.date_utc } else { fact.date_utc };
            if date <= 0 { continue; }
            let Some(header_id) = msg.header.get("message_id").and_then(Value::as_str) else { continue; };
            let mut senders = crate::parse_participant_addresses(&msg.address);
            if senders.is_empty() { senders = crate::parse_participant_addresses(&msg.sender); }
            senders.extend(header_addresses(msg, &["reply_to"]));
            if senders.is_empty() { continue; }
            let ids = crate::thread_ids(header_id);
            if ids.len() != 1 { continue; }
            for id in ids {
                targets.entry((format!("smtp:{}", msg.account_key), id)).or_default().push((fact.reference.as_str(), date, senders.clone()));
                earliest = earliest.min(date);
            }
        }
    }
    let mut answered = BTreeSet::new();
    if targets.is_empty() { return Ok(answered); }
    let mut stmt = db.prepare(
        "SELECT account_key,created_at,substr(raw,1,65536) FROM outgoing_operations
         WHERE status IN ('accepted','append_pending','synced') AND created_at>=?1"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([earliest], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?))).map_err(|e| e.to_string())?;
    for row in rows {
        let (account, sent_at, raw) = row.map_err(|e| e.to_string())?;
        let Ok((headers, _)) = mailparse::parse_headers(&raw) else { continue; };
        let mut recipients = Vec::new();
        for field in ["To", "Cc", "Bcc"] {
            for value in headers.get_all_values(field) { recipients.extend(crate::parse_participant_addresses(&value)); }
        }
        let explicit = headers.get_all_values("In-Reply-To").join(" ");
        let references = headers.get_all_values("References").join(" ");
        if let Some(reference) = reply_parent(&explicit, &references) {
            if let Some(matches) = targets.get(&(account.clone(), reference)) {
                for (fact, date, senders) in matches {
                    if sent_at > *date && addresses_overlap(senders, &recipients) {
                        answered.insert((*fact).to_string());
                    }
                }
            }
        }
    }
    Ok(answered)
}

struct RawContext {
    catalog: OrgCatalog,
    control_coverage: Value,
    local_answered_requests: BTreeSet<String>,
    facts: Vec<FactDoc>,
    messages: BTreeMap<String, Msg>,
    org_messages: BTreeMap<i64, BTreeSet<String>>,
    comp_messages: BTreeMap<String, BTreeSet<String>>,
    facts_by_root: BTreeMap<String, Vec<usize>>,
    fact_root: Vec<String>,
    verified_orgs: BTreeMap<String, BTreeSet<i64>>,
    thread_key_by_msg: BTreeMap<String, String>,
}

// An explicit ancillary question is an event, not another sale request.
// Persisted text evidence is resolved against the same message identities used
// by control. Resolving at snapshot build also handles archive arrival order.
struct FollowupEvent {
    message_id: String,
    account_key: String,
    sender: String,
    parent_header: String,
    requirements: Vec<String>,
}

fn load_followup_events(db: &Connection) -> Result<Vec<FollowupEvent>, String> {
    let mut stmt = db.prepare(
        "SELECT a.message_id,m.account,a.result_json FROM analysis_runs a
         JOIN mail_messages m ON m.id=a.message_id
         WHERE a.provider='local-rules' AND a.prompt_version=?1 AND a.status='completed'
           AND NOT EXISTS(SELECT 1 FROM analysis_runs newer WHERE newer.message_id=a.message_id
             AND newer.provider=a.provider AND newer.prompt_version=a.prompt_version AND newer.status='completed' AND newer.id>a.id)"
    ).map_err(|e|e.to_string())?;
    let rows = stmt.query_map([crate::document_intel::MAIL_FOLLOWUP_PROMPT], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?))).map_err(|e|e.to_string())?;
    let mut events=Vec::new();
    for row in rows {
        let (message_id,account_key,raw)=row.map_err(|e|e.to_string())?;
        let Some(value)=raw.as_deref().and_then(|s|serde_json::from_str::<Value>(s).ok()) else {continue;};
        if value["kind"]!="followup" {continue;}
        let (Some(sender),Some(parent_header))=(value["sender"].as_str(),value["parentHeader"].as_str()) else {continue;};
        if sender.is_empty() || parent_header.is_empty() {continue;}
        let requirements: BTreeSet<String>=value["requirements"].as_array().into_iter().flatten().filter_map(|r|match r["kind"].as_str()? {
            "photo"=>Some("отправить фотографию".into()),
            "passport"=>Some("предоставить паспорт".into()),
            "certificate"=>Some("предоставить сертификат".into()),
            "delivery_time"=>Some("сообщить срок поставки".into()),
            _=>None,
        }).collect();
        if requirements.is_empty() {continue;}
        events.push(FollowupEvent{message_id,account_key,sender:sender.into(),parent_header:parent_header.into(),requirements:requirements.into_iter().collect()});
    }
    Ok(events)
}

fn followup_fact_docs(events: &[FollowupEvent], facts: &[FactDoc], messages: &BTreeMap<String, Msg>, verified: &BTreeMap<String,BTreeSet<i64>>) -> Vec<FactDoc> {
    let mut by_header: BTreeMap<(String,String), Vec<&Msg>>=BTreeMap::new();
    for msg in messages.values() {
        let ids=crate::thread_ids(header_text(msg,"message_id"));
        if ids.len()==1 {by_header.entry((msg.account_key.clone(),ids[0].clone())).or_default().push(msg);}
    }
    let mut requests: BTreeMap<&str,Vec<&FactDoc>>=BTreeMap::new();
    for fact in facts.iter().filter(|f| f.kind=="request" && f.direction=="incoming" && f.followup_of.is_none()) {
        for id in &fact.source_messages {requests.entry(id.as_str()).or_default().push(fact);}
    }
    let immediate_parent=|child: &Msg| -> Option<&Msg> {
        let parent=reply_parent(header_text(child,"in_reply_to"),header_text(child,"references"))?;
        let matches=by_header.get(&(child.account_key.clone(),parent))?;
        if matches.len()!=1 {return None;}
        let source=matches[0];
        if !directly_replies_to(child,source) {return None;}
        // Require participant evidence for the new inference; old cache
        // envelopes without recipient metadata cannot establish this link.
        if child.incoming && source.outgoing {
            if !addresses_overlap(&sender_addresses(child),&header_addresses(source,&["to","cc"])) {return None;}
        } else if child.outgoing && source.incoming {
            let mut allowed=sender_addresses(source);
            allowed.extend(header_addresses(source,&["reply_to"]));
            if !addresses_overlap(&header_addresses(child,&["to","cc"]),&allowed) {return None;}
        }
        Some(source)
    };
    let mut out=Vec::new();
    for event in events {
        let Some(msg)=messages.get(&event.message_id) else {continue;};
        if !msg.incoming || msg.account_key!=event.account_key || msg.date_utc<=0
            || !sender_addresses(msg).iter().any(|s|s.eq_ignore_ascii_case(&event.sender))
            || reply_parent(header_text(msg,"in_reply_to"),header_text(msg,"references")).as_deref()!=Some(event.parent_header.as_str()) {
            continue;
        }
        if requests.contains_key(msg.message_id.as_str()) {continue;}
        let Some(parent)=immediate_parent(msg) else {continue;};
        // Support a direct follow-up to the original request, or the usual
        // customer -> manager reply -> original request sequence. Never
        // traverse arbitrary conversation ancestors or subject matches.
        let original=if parent.incoming {parent}
        else if parent.outgoing {
            let Some(original)=immediate_parent(parent).filter(|m|m.incoming) else {continue;};
            original
        } else {continue;};
        if !addresses_overlap(&sender_addresses(original),&sender_addresses(msg)) {continue;}
        let Some(candidates)=requests.get(original.message_id.as_str()) else {continue;};
        if candidates.len()!=1 {continue;}
        let root=candidates[0];
        if let Some(org)=root.org_id {
            if verified.get(&msg.message_id).is_some_and(|ids|ids.len()!=1 || !ids.contains(&org)) {continue;}
        }
        // Copy only customer context. Keep the follow-up date and source
        // separate, so an earlier answer cannot close this new question.
        let mut fact=root.clone();
        fact.reference=format!("mail_followup:{}",msg.message_id);
        fact.date_utc=msg.date_utc;
        fact.date_text=Some(date_from_unix_utc(msg.date_utc));
        fact.source_messages=vec![msg.message_id.clone()];
        fact.account_keys=BTreeSet::from([msg.account_key.clone()]);
        fact.document_id=None;
        fact.number=None;
        fact.due_date=None;
        fact.followup_of=Some(root.reference.clone());
        fact.followup_requirements=event.requirements.clone();
        out.push(fact);
    }
    out
}

fn load_context(db: &Connection) -> Result<RawContext, String> {
    let catalog = load_org_catalog(db)?;
    let (invoice_facts, _) = canonical_invoices(db)?;
    let (sales_facts, _) = canonical_sales(db)?;
    // The control screen only displays canonical/included counts. Reuse the
    // canonical read-model instead of scanning the entire mail archive again.
    let control_coverage = json!({
        "invoices": {"canonicalFacts": invoice_facts.len(), "includedFacts": invoice_facts.iter().filter(|v| v["included"].as_bool() == Some(true)).count()},
        "salesFacts": {"canonicalFacts": sales_facts.len(), "includedFacts": sales_facts.iter().filter(|v| v["included"].as_bool() == Some(true)).count()},
    });
    let mut facts = invoice_fact_docs(&invoice_facts);
    facts.extend(sales_fact_docs(&sales_facts, &catalog));
    let followup_events=load_followup_events(db)?;
    let mut seed_ids: BTreeSet<String> = followup_events.iter().map(|e|e.message_id.clone()).collect();
    let mut fact_source_groups = Vec::new();
    for fact in &facts {
        for id in &fact.source_messages { seed_ids.insert(id.clone()); }
        fact_source_groups.push(fact.source_messages.clone());
    }
    let dsu = build_thread_dsu(db, &seed_ids, &fact_source_groups)?;
    let comp_messages = dsu.components();
    let mut all_ids: BTreeSet<String> = comp_messages.values().flat_map(|s| s.iter().cloned()).collect();
    all_ids.extend(seed_ids.iter().cloned());
    let mut messages = load_messages(db, &all_ids)?;
    let verified = verified_orgs_for_messages(db, &messages, &catalog)?;
    // Derive request/offer organization from verified message links when no explicit INN was found.
    for fact in &mut facts {
        if fact.org_id.is_some() || fact.kind != "sales" && fact.kind != "request" { continue; }
        let mut orgs: BTreeSet<i64> = fact.candidate_orgs.clone();
        for message_id in &fact.source_messages {
            if let Some(found) = verified.get(message_id) { orgs.extend(found.iter().copied()); }
        }
        if orgs.len() == 1 {
            fact.org_id = orgs.iter().next().copied();
            fact.org_link_status = "derived_verified".into();
            fact.candidate_orgs.clear();
        } else if orgs.len() > 1 {
            fact.candidate_orgs = orgs;
            fact.org_link_status = "ambiguous".into();
        }
    }
    let followups=followup_fact_docs(&followup_events,&facts,&messages,&verified);
    facts.extend(followups);
    // Load verified-org mail around the earliest commercial fact per organization.
    let mut earliest_org: BTreeMap<i64, i64> = BTreeMap::new();
    for fact in &facts {
        if let Some(org) = fact.org_id {
            let entry = earliest_org.entry(org).or_insert(fact.date_utc);
            if fact.date_utc > 0 && (*entry == 0 || fact.date_utc < *entry) { *entry = fact.date_utc; }
        }
    }
    let mut org_messages: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    let mut extra_ids: BTreeSet<String> = BTreeSet::new();
    for (org, first_date) in earliest_org {
        let min_date = if first_date > 0 { first_date - 30 * 86_400 } else { 0 };
        let ids = org_linked_message_ids(db, org, min_date)?;
        for id in &ids { if !messages.contains_key(id) { extra_ids.insert(id.clone()); } }
        org_messages.insert(org, ids);
    }
    if !extra_ids.is_empty() {
        let extra = load_messages(db, &extra_ids)?;
        messages.extend(extra);
    }
    // Each DSU member belongs to one component. Build its reverse index
    // once instead of walking all components for every fact and message.
    let mut thread_key_by_msg = BTreeMap::new();
    for (root, members) in &comp_messages {
        for id in members {
            if messages.contains_key(id) {thread_key_by_msg.insert(id.clone(),root.clone());}
        }
    }
    let all_roots: BTreeMap<&str,&str> = comp_messages.iter().flat_map(|(root,members)|members.iter().map(move |id|(id.as_str(),root.as_str()))).collect();
    let mut facts_by_root: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut fact_root = Vec::with_capacity(facts.len());
    for (index, fact) in facts.iter().enumerate() {
        let root = fact.source_messages.iter().find_map(|id| all_roots.get(id.as_str()).map(|r|(*r).to_string()))
            .unwrap_or_else(|| format!("fact:{}", fact.reference));
        fact_root.push(root.clone());
        facts_by_root.entry(root).or_default().push(index);
    }
    drop(all_roots);
    let local_answered_requests = confirmed_local_request_replies(db, &facts, &messages)?;
    Ok(RawContext { catalog, control_coverage, local_answered_requests, facts, messages, org_messages, comp_messages, facts_by_root, fact_root, verified_orgs: verified, thread_key_by_msg })
}

fn confirmed_invoices(ctx: &RawContext, fact_indices: &[usize]) -> Vec<ConfirmedInvoice> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for index in fact_indices {
        let fact = &ctx.facts[*index];
        if fact.kind != "invoice" { continue; }
        if !seen.insert(fact.reference.clone()) { continue; }
        out.push(ConfirmedInvoice {
            reference: fact.reference.clone(),
            number: fact.number.clone(),
            currency: fact.currency.clone().unwrap_or_else(|| "UNKNOWN".into()),
            total_minor: fact.total_minor,
            invoice_date: fact.date_text.clone(),
            date_utc: fact.date_utc,
        });
    }
    out
}

fn totals(confirmed: &[ConfirmedInvoice]) -> BTreeMap<String, i64> {
    let mut map = BTreeMap::new();
    for inv in confirmed { *map.entry(inv.currency.clone()).or_insert(0) += inv.total_minor; }
    map
}

fn account_keys(facts: &[&FactDoc], messages: &[&Msg]) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for fact in facts { keys.extend(fact.account_keys.iter().cloned()); }
    for msg in messages { if !msg.account_key.is_empty() { keys.insert(msg.account_key.clone()); } }
    keys
}

fn pick_primary_message(msgs: &[&Msg], prefer_outgoing: bool) -> Option<Msg> {
    let mut sorted = msgs.to_vec();
    sorted.sort_by(|a, b| a.date_utc.cmp(&b.date_utc).then_with(|| a.message_id.cmp(&b.message_id)));
    if prefer_outgoing {
        sorted.iter().rev().find(|m| m.outgoing).or_else(|| sorted.last()).map(|m| (*m).clone())
    } else {
        sorted.last().map(|m| (*m).clone())
    }
}

fn build_raw_cases(db: &Connection, ctx: &RawContext, now: i64) -> Result<Vec<Case>, String> {
    let mut cases: Vec<Case> = Vec::new();
    // 1. Issued invoices without any subsequent incoming client message.
    for (index, fact) in ctx.facts.iter().enumerate() {
        if fact.kind != "invoice" { continue; }
        let root = &ctx.fact_root[index];
        let comp: BTreeSet<String> = ctx.comp_messages.get(root).cloned().unwrap_or_default();
        let org_scope: BTreeSet<String> = fact.org_id.and_then(|org| ctx.org_messages.get(&org).cloned()).unwrap_or_default();
        let scope_ids = combine_message_ids(&comp, &org_scope);
        let scope = related_fact_messages(fact, &scope_ids, &ctx.messages);
        let reacted = scope.iter().any(|m| m.incoming && replies_to_fact(m, fact, &ctx.messages));
        if reacted { continue; }
        let days = if fact.date_utc > 0 { ((now - fact.date_utc).max(0)) / 86_400 } else { 0 };
        let (priority, due_state) = priority_for("invoice_reaction", days, None, now);
        let confirmed = confirmed_invoices(ctx, &[index]);
        let totals_map = totals(&confirmed);
        let primary = pick_primary_message(&scope, true).or_else(|| fact.source_messages.first().and_then(|id| ctx.messages.get(id)).cloned());
        let latest = latest_of(&scope).cloned();
        let parts = vec![fact.reference.clone(), doc_signature(fact), msg_signature(latest.as_ref()), scope.len().to_string()];
        let docs = case_documents(db, &[fact], &ctx.messages)?;
        let org = fact.org_id.and_then(|id| ctx.catalog.by_id.get(&id));
        let fact_refs = [fact];
        cases.push(Case {
            case_key: format!("invoice_reaction:{}", fact.reference),
            tab: "invoices".into(),
            case_type: "invoice_reaction".into(),
            title: format!("Счёт №{} — нет наблюдаемой реакции", fact.number.as_deref().unwrap_or("б/н")),
            reason_code: "no_incoming_after_invoice".into(),
            reason: "Не найдено входящего письма, непосредственно связанного с отправкой этого счёта. Отсутствие найденной реакции не означает отсутствие оплаты; статус оплаты неизвестен.".into(),
            base_date: fact.date_text.clone(),
            date_utc: fact.date_utc,
            due_date: None,
            days_waiting: days,
            due_state,
            priority,
            organization_id: fact.org_id,
            organization_name: org.and_then(|o| o.name.clone()).or_else(|| fact.party_name.clone()),
            organization_inn: org.map(|o| o.inn.clone()),
            link_status: fact.org_link_status.clone(),
            organization_link_confirmed: fact.org_id.is_some(),
            candidate_orgs: fact.candidate_orgs.clone(),
            candidate_decisions: BTreeMap::new(),
            manager_id: org.and_then(|o| o.manager_id),
            manager_name: org.and_then(|o| o.manager_name.clone()),
            confirmed_invoices: confirmed,
            totals_by_currency: totals_map,
            event_fingerprint: fingerprint(&parts),
            stored_status: None,
            effective_status: "active".into(),
            reopened: false,
            status_reason: None,
            snoozed_until: None,
            note: None,
            primary_message: primary,
            latest_message: latest,
            conversation_message_count: scope.len(),
            messages: scope.iter().take(20).map(|m| (*m).clone()).collect(),
            documents: docs,
            account_keys: account_keys(&fact_refs, &scope),
            fact_reference: Some(fact.reference.clone()),
            thread_key: ctx.thread_key_by_msg.get(&fact.source_messages.first().cloned().unwrap_or_default()).cloned(),
            source_fact_type: Some("payment_invoice".into()),
        });
    }
    // 2. Incoming requests without an outgoing response (message, document or same-thread document).
    for (index, fact) in ctx.facts.iter().enumerate() {
        if fact.kind != "request" || fact.direction != "incoming" { continue; }
        let root = &ctx.fact_root[index];
        let comp: BTreeSet<String> = ctx.comp_messages.get(root).cloned().unwrap_or_default();
        let org_scope: BTreeSet<String> = fact.org_id.and_then(|org| ctx.org_messages.get(&org).cloned()).unwrap_or_default();
        let scope_ids = combine_message_ids(&comp, &org_scope);
        let scope = related_fact_messages(fact, &scope_ids, &ctx.messages);
        let answered_by_message = scope.iter().any(|m| m.outgoing && replies_to_fact(m, fact, &ctx.messages));
        if answered_by_message || ctx.local_answered_requests.contains(&fact.reference) { continue; }
        let mut candidates = fact.candidate_orgs.clone();
        let mut org_id = fact.org_id;
        if org_id.is_none() {
            for id in &comp {
                if let Some(orgs) = ctx.verified_orgs.get(id) { candidates.extend(orgs.iter().copied()); }
            }
        }
        let link_status = if org_id.is_some() {
            fact.org_link_status.clone()
        } else if candidates.len() == 1 {
            org_id = candidates.iter().next().copied();
            candidates.clear();
            "derived_verified".into()
        } else if candidates.len() > 1 {
            "ambiguous".into()
        } else {
            "unlinked".into()
        };
        let days = if fact.date_utc > 0 { ((now - fact.date_utc).max(0)) / 86_400 } else { 0 };
        let (priority, due_state) = priority_for("request_no_response", days, fact.due_date.as_deref(), now);
        let primary = fact.source_messages.iter().filter_map(|id| ctx.messages.get(id)).filter(|msg| msg.incoming).max_by_key(|msg| msg.date_utc).cloned().or_else(|| fact.source_messages.iter().find_map(|id| ctx.messages.get(id)).cloned()).or_else(|| pick_primary_message(&scope, false));
        let latest = latest_of(&scope).cloned();
        let parts = vec![fact.reference.clone(), doc_signature(fact), msg_signature(latest.as_ref()), scope.len().to_string()];
        let docs = case_documents(db, &[fact], &ctx.messages)?;
        let org = org_id.and_then(|id| ctx.catalog.by_id.get(&id));
        let fact_refs = [fact];
        cases.push(Case {
            case_key: format!("request_no_response:{}", fact.reference),
            tab: "requests".into(),
            case_type: "request_no_response".into(),
            title: if fact.followup_of.is_some() {
                format!("Уточнение: {}", fact.followup_requirements.join(", "))
            } else if let Some(number) = fact.number.as_deref() {
                format!("Заявка №{number} — связанный ответ не найден")
            } else if fact.document_id.is_none() {
                let subject = primary.as_ref().map(|m| m.subject.trim()).filter(|s| !s.is_empty()).unwrap_or("Запрос из письма");
                format!("{} — связанный ответ не найден", subject.chars().take(100).collect::<String>())
            } else { "Заявка без номера — связанный ответ не найден".into() },
            reason_code: if fact.followup_of.is_some() { "client_followup_without_reply".into() } else { "no_outgoing_response_after_request".into() },
            reason: if fact.followup_of.is_some() {
                format!("После предыдущей переписки клиент просит: {}. Связанный ответ на это уточнение не найден.",fact.followup_requirements.join(", "))
            } else { "Не найден исходящий ответ, непосредственно связанный с этой заявкой. Ответы по другим запросам организации не учитываются.".into() },
            base_date: fact.date_text.clone(),
            date_utc: fact.date_utc,
            due_date: fact.due_date.clone(),
            days_waiting: days,
            due_state,
            priority,
            organization_id: org_id,
            organization_name: org.and_then(|o| o.name.clone()).or_else(|| fact.party_name.clone()),
            organization_inn: org.map(|o| o.inn.clone()),
            link_status,
            organization_link_confirmed: org_id.is_some(),
            candidate_orgs: candidates,
            candidate_decisions: BTreeMap::new(),
            manager_id: org.and_then(|o| o.manager_id),
            manager_name: org.and_then(|o| o.manager_name.clone()),
            confirmed_invoices: Vec::new(),
            totals_by_currency: BTreeMap::new(),
            event_fingerprint: fingerprint(&parts),
            stored_status: None,
            effective_status: "active".into(),
            reopened: false,
            status_reason: None,
            snoozed_until: None,
            note: None,
            primary_message: primary,
            latest_message: latest,
            conversation_message_count: scope.len(),
            messages: scope.iter().take(20).map(|m| (*m).clone()).collect(),
            documents: docs,
            account_keys: account_keys(&fact_refs, &scope),
            fact_reference: Some(fact.followup_of.clone().unwrap_or_else(||fact.reference.clone())),
            thread_key: ctx.thread_key_by_msg.get(&fact.source_messages.first().cloned().unwrap_or_default()).cloned(),
            source_fact_type: Some(fact.document_type.clone()),
        });
    }
    // 3. Unfinished commercial discussions where a client message is the last significant event.
    for (root, indices) in &ctx.facts_by_root {
        let has_outgoing_doc = indices.iter().any(|i| {
            let f = &ctx.facts[*i];
            f.kind != "request" && f.direction == "outgoing_confirmed" && matches!(f.document_type.as_str(), "commercial_offer" | "payment_invoice" | "contract" | "specification")
        });
        if !has_outgoing_doc { continue; }
        let comp: BTreeSet<String> = ctx.comp_messages.get(root).cloned().unwrap_or_default();
        let comp_msgs = scope_messages(&comp.iter().cloned().collect::<Vec<_>>(), &ctx.messages);
        let Some(latest) = latest_of(&comp_msgs) else { continue; };
        if !latest.incoming || latest.date_utc == 0 { continue; }
        if indices.iter().any(|i| ctx.facts[*i].followup_of.is_some() && ctx.facts[*i].source_messages.contains(&latest.message_id)) { continue; }
        let related_indices: Vec<usize> = indices.iter().copied().filter(|i| {
            let f = &ctx.facts[*i];
            f.kind != "request" && f.direction == "outgoing_confirmed" && replies_to_fact(latest, f, &ctx.messages)
        }).collect();
        let related: Vec<&FactDoc> = related_indices.iter().map(|i| &ctx.facts[*i]).collect();
        if related.is_empty() { continue; }
        let first_fact = related.iter().max_by_key(|f| f.date_utc).copied().unwrap_or(related[0]);
        let c_invoices = confirmed_invoices(ctx, &related_indices);
        let totals_map = totals(&c_invoices);
        let days = ((now - latest.date_utc).max(0)) / 86_400;
        let due = related_indices.iter().filter_map(|i| ctx.facts[*i].due_date.clone()).min();
        let (priority, due_state) = priority_for("open_discussion", days, due.as_deref(), now);
        let org_id = first_fact.org_id.or_else(|| related_indices.iter().find_map(|i| ctx.facts[*i].org_id));
        let mut candidates: BTreeSet<i64> = first_fact.candidate_orgs.clone();
        if org_id.is_none() {
            for id in &comp { if let Some(orgs) = ctx.verified_orgs.get(id) { candidates.extend(orgs.iter().copied()); } }
            for i in &related_indices { candidates.extend(ctx.facts[*i].candidate_orgs.iter().copied()); }
        }
        let link_status = if org_id.is_some() { "known" } else if candidates.len() == 1 { "derived_verified" } else if candidates.len() > 1 { "ambiguous" } else { "unlinked" };
        let org_id = if link_status == "derived_verified" { candidates.iter().next().copied() } else { org_id };
        let org = org_id.and_then(|id| ctx.catalog.by_id.get(&id));
        let source_ids: Vec<String> = related.iter().flat_map(|f| f.source_messages.iter().cloned()).collect();
        let primary = comp_msgs.iter().rev().find(|m| m.incoming).or(Some(&latest)).map(|m| (*m).clone()).or_else(|| source_ids.first().and_then(|id| ctx.messages.get(id)).cloned());
        let mut parts = vec!["discussion".into(), root.clone(), msg_signature(Some(latest)), comp.len().to_string()];
        for i in &related_indices { parts.push(doc_signature(&ctx.facts[*i])); }
        let docs = case_documents(db, &related, &ctx.messages)?;
        let fact_refs: Vec<&FactDoc> = related_indices.iter().map(|i| &ctx.facts[*i]).collect();
        let reason = if first_fact.document_type == "payment_invoice" {
            "Последнее сообщение в обсуждении — входящее от клиента после счёта; исходящего ответа после него не найдено. Это не означает отсутствие оплаты."
        } else {
            "Последнее сообщение в коммерческом обсуждении — входящее от клиента; исходящего ответа после него не найдено."
        };
        cases.push(Case {
            case_key: format!("open_discussion:thread:{root}"),
            tab: "discussions".into(),
            case_type: "open_discussion".into(),
            title: format!("Открытый вопрос: {}", org.and_then(|o| o.name.clone()).or_else(|| first_fact.party_name.clone()).unwrap_or_else(|| "клиент не определён".into())),
            reason_code: "client_message_without_reply".into(),
            reason: reason.into(),
            base_date: Some(date_from_unix_utc(latest.date_utc)),
            date_utc: latest.date_utc,
            due_date: due,
            days_waiting: days,
            due_state,
            priority,
            organization_id: org_id,
            organization_name: org.and_then(|o| o.name.clone()).or_else(|| first_fact.party_name.clone()),
            organization_inn: org.map(|o| o.inn.clone()),
            link_status: link_status.into(),
            organization_link_confirmed: org_id.is_some(),
            candidate_orgs: if org_id.is_some() { BTreeSet::new() } else { candidates },
            candidate_decisions: BTreeMap::new(),
            manager_id: org.and_then(|o| o.manager_id),
            manager_name: org.and_then(|o| o.manager_name.clone()),
            confirmed_invoices: c_invoices,
            totals_by_currency: totals_map,
            event_fingerprint: fingerprint(&parts),
            stored_status: None,
            effective_status: "active".into(),
            reopened: false,
            status_reason: None,
            snoozed_until: None,
            note: None,
            primary_message: primary,
            latest_message: Some(latest.clone()),
            conversation_message_count: comp_msgs.len(),
            messages: comp_msgs.iter().rev().take(20).collect::<Vec<_>>().into_iter().rev().map(|m| (*m).clone()).collect(),
            documents: docs,
            account_keys: account_keys(&fact_refs, &comp_msgs),
            fact_reference: Some(first_fact.reference.clone()),
            thread_key: Some(root.clone()),
            source_fact_type: Some(first_fact.document_type.clone()),
        });
    }
    // 4. Each outgoing offer is evaluated separately, not by the latest
    // unrelated document within the same conversation component.
    for (index, fact) in ctx.facts.iter().enumerate() {
        if fact.kind != "sales" || !matches!(fact.document_type.as_str(), "commercial_offer" | "contract" | "specification") { continue; }
        if fact.direction != "outgoing_confirmed" { continue; }
        let root = &ctx.fact_root[index];
        let comp: BTreeSet<String> = ctx.comp_messages.get(root).cloned().unwrap_or_default();
        let org_scope: BTreeSet<String> = fact.org_id.and_then(|org| ctx.org_messages.get(&org).cloned()).unwrap_or_default();
        let scope_ids = combine_message_ids(&comp, &org_scope);
        let scope = related_fact_messages(fact, &scope_ids, &ctx.messages);
        if scope.iter().any(|m| m.incoming && replies_to_fact(m, fact, &ctx.messages)) { continue; }
        let days = if fact.date_utc > 0 { ((now - fact.date_utc).max(0)) / 86_400 } else { 0 };
        let (priority, due_state) = priority_for("open_discussion", days, fact.due_date.as_deref(), now);
        let primary = pick_primary_message(&scope, true).or_else(|| fact.source_messages.first().and_then(|id| ctx.messages.get(id)).cloned());
        let latest = latest_of(&scope).cloned();
        let mut candidates: BTreeSet<i64> = fact.candidate_orgs.clone();
        if fact.org_id.is_none() {
            for id in &comp { if let Some(orgs) = ctx.verified_orgs.get(id) { candidates.extend(orgs.iter().copied()); } }
        }
        let org_id = fact.org_id.or_else(|| if candidates.len() == 1 { candidates.iter().next().copied() } else { None });
        let link_status = if fact.org_id.is_some() { fact.org_link_status.as_str() } else if org_id.is_some() { "derived_verified" } else if candidates.len() > 1 { "ambiguous" } else { "unlinked" };
        let org = org_id.and_then(|id| ctx.catalog.by_id.get(&id));
        let label = match fact.document_type.as_str() { "commercial_offer" => "КП", "contract" => "Договор", _ => "Спецификация" };
        let parts = vec![fact.reference.clone(), doc_signature(fact), msg_signature(latest.as_ref()), scope.len().to_string()];
        let docs = case_documents(db, &[fact], &ctx.messages)?;
        cases.push(Case {
            case_key: format!("open_discussion:offer:{}", fact.reference),
            tab: "discussions".into(),
            case_type: "offer_without_response".into(),
            title: format!("{label} №{} — нет ответа", fact.number.as_deref().unwrap_or("б/н")),
            reason_code: "no_incoming_after_outgoing_document".into(),
            reason: format!("Не найдено входящего письма, непосредственно связанного с отправкой этого документа ({label}). Статус заказа и оплаты неизвестен."),
            base_date: fact.date_text.clone(),
            date_utc: fact.date_utc,
            due_date: fact.due_date.clone(),
            days_waiting: days,
            due_state,
            priority,
            organization_id: org_id,
            organization_name: org.and_then(|o| o.name.clone()).or_else(|| fact.party_name.clone()),
            organization_inn: org.map(|o| o.inn.clone()),
            link_status: link_status.into(),
            organization_link_confirmed: org_id.is_some(),
            candidate_orgs: if org_id.is_some() { BTreeSet::new() } else { candidates },
            candidate_decisions: BTreeMap::new(),
            manager_id: org.and_then(|o| o.manager_id),
            manager_name: org.and_then(|o| o.manager_name.clone()),
            confirmed_invoices: Vec::new(),
            totals_by_currency: BTreeMap::new(),
            event_fingerprint: fingerprint(&parts),
            stored_status: None,
            effective_status: "active".into(),
            reopened: false,
            status_reason: None,
            snoozed_until: None,
            note: None,
            primary_message: primary,
            latest_message: latest,
            conversation_message_count: scope.len(),
            messages: scope.iter().take(20).map(|m| (*m).clone()).collect(),
            documents: docs,
            account_keys: account_keys(&[fact], &scope),
            fact_reference: Some(fact.reference.clone()),
            thread_key: ctx.thread_key_by_msg.get(&fact.source_messages.first().cloned().unwrap_or_default()).cloned(),
            source_fact_type: Some(fact.document_type.clone()),
        });
    }
    Ok(cases)
}

struct CaseDecisionRow { status: String, snoozed_until: Option<i64>, fingerprint: String, note: Option<String> }

fn apply_decisions(db: &Connection, ctx: &RawContext, mut cases: Vec<Case>, now: i64) -> Result<Vec<Case>, String> {
    let mut stored: BTreeMap<String, CaseDecisionRow> = BTreeMap::new();
    {
        let mut stmt = db.prepare("SELECT case_key,status,snoozed_until,event_fingerprint,note FROM control_cases").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, CaseDecisionRow {
            status: r.get(1)?, snoozed_until: r.get(2)?, fingerprint: r.get(3)?, note: r.get(4)?,
        }))).map_err(|e| e.to_string())?;
        for row in rows { let (key, value) = row.map_err(|e| e.to_string())?; stored.insert(key, value); }
    }
    let mut links: BTreeMap<String, BTreeMap<i64, String>> = BTreeMap::new();
    {
        let mut stmt = db.prepare("SELECT case_key,target_key,decision FROM control_link_decisions WHERE target_type='organization'").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (case_key, target, decision) = row.map_err(|e| e.to_string())?;
            if let Ok(org_id) = target.parse::<i64>() { links.entry(case_key).or_default().insert(org_id, decision); }
        }
    }
    for case in &mut cases {
        let decisions = links.get(&case.case_key).cloned().unwrap_or_default();
        // Apply organization candidates requiring manual confirmation.
        if case.organization_id.is_none() && !case.candidate_orgs.is_empty() {
            let confirmed: Vec<i64> = case.candidate_orgs.iter().copied().filter(|id| decisions.get(id).map(|d| d == "confirmed").unwrap_or(false)).collect();
            let rejected_count = case.candidate_orgs.iter().filter(|id| decisions.get(*id).map(|d| d == "rejected").unwrap_or(false)).count();
            if let Some(org_id) = confirmed.first().copied() {
                if let Some(org) = ctx.catalog.by_id.get(&org_id) {
                    case.organization_id = Some(org_id);
                    case.organization_name = org.name.clone();
                    case.organization_inn = Some(org.inn.clone());
                    case.manager_id = org.manager_id;
                    case.manager_name = org.manager_name.clone();
                    case.link_status = "confirmed_manual".into();
                    case.organization_link_confirmed = true;
                }
            } else if rejected_count == case.candidate_orgs.len() {
                case.link_status = "unlinked".into();
            }
        }
        case.candidate_decisions = decisions;
        if let Some(row) = stored.get(&case.case_key) {
            case.stored_status = Some(row.status.clone());
            case.snoozed_until = row.snoozed_until;
            case.note = row.note.clone();
            match row.status.as_str() {
                "done" => {
                    if row.fingerprint == case.event_fingerprint {
                        case.effective_status = "done".into();
                    } else {
                        case.effective_status = "reopened".into();
                        case.reopened = true;
                        case.status_reason = Some("new_significant_events_after_done".into());
                    }
                }
                "snoozed" => {
                    if row.fingerprint != case.event_fingerprint {
                        case.effective_status = "reopened".into();
                        case.reopened = true;
                        case.status_reason = Some("new_significant_events_while_snoozed".into());
                    } else if row.snoozed_until.unwrap_or(0) > now {
                        case.effective_status = "snoozed".into();
                    } else {
                        case.effective_status = "active".into();
                        case.status_reason = Some("snooze_expired".into());
                    }
                }
                _ => { case.effective_status = "active".into(); }
            }
        }
    }
    Ok(cases)
}

fn matches_scope(case: &Case, filter: &ControlFilter, ignore_tab: bool, ignore_status: bool, date_from: Option<i64>, date_to: Option<i64>) -> bool {
    if let Some(from) = date_from { if case.date_utc < from { return false; } }
    if let Some(to) = date_to { if case.date_utc > to { return false; } }
    if !ignore_tab {
        if let Some(tab) = filter.tab.as_deref().filter(|t| !t.is_empty() && *t != "all") {
            if case.tab != tab { return false; }
        }
    }
    if !ignore_status {
        let status = filter.status.as_deref().unwrap_or("active");
        if status != "all" {
            let ok = match status {
                "active" => matches!(case.effective_status.as_str(), "active" | "reopened"),
                "snoozed" => case.effective_status == "snoozed",
                "done" => case.effective_status == "done",
                "reopened" => case.effective_status == "reopened",
                _ => true,
            };
            if !ok { return false; }
        }
    }
    if let Some(account) = filter.account_key.as_deref().filter(|v| !v.is_empty()) {
        if !case.account_keys.contains(account) { return false; }
    }
    if let Some(manager) = filter.manager_id {
        if case.manager_id != Some(manager) { return false; }
    }
    if let Some(ids) = &filter.manager_ids {
        if !case.manager_id.is_some_and(|id| ids.contains(&id)) { return false; }
    }
    if let Some(names) = &filter.manager_names {
        if !case.manager_name.as_deref().is_some_and(|name| names.iter().any(|allowed| name.trim().to_lowercase() == allowed.trim().to_lowercase())) { return false; }
    }
    if let Some(org) = filter.organization_id {
        if case.organization_id != Some(org) { return false; }
    }
    if let Some(currency) = filter.currency.as_deref().filter(|v| !v.is_empty()) {
        if !case.confirmed_invoices.iter().any(|inv| inv.currency == currency) { return false; }
    }
    if let Some(query) = filter.query.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let q = query.to_lowercase();
        let hay = [
            case.case_key.clone(), case.title.clone(), case.reason.clone(), case.organization_name.clone().unwrap_or_default(),
            case.organization_inn.clone().unwrap_or_default(), case.manager_name.clone().unwrap_or_default(),
            case.fact_reference.clone().unwrap_or_default(), case.note.clone().unwrap_or_default(),
            case.primary_message.as_ref().map(|m| format!("{} {}", m.subject, m.address)).unwrap_or_default(),
        ].join(" ").to_lowercase();
        if !hay.contains(&q) { return false; }
    }
    true
}

fn sort_cases(cases: &mut [Case], sort: Option<&str>) {
    let key = sort.unwrap_or("priority");
    cases.sort_by(|a, b| {
        let ord = match key {
            "waiting" => b.days_waiting.cmp(&a.days_waiting),
            "date" => b.date_utc.cmp(&a.date_utc),
            "organization" => a.organization_name.as_deref().unwrap_or("\u{ffff}").to_lowercase().cmp(&b.organization_name.as_deref().unwrap_or("\u{ffff}").to_lowercase()),
            _ => {
                b.priority["score"].as_i64().unwrap_or(0).cmp(&a.priority["score"].as_i64().unwrap_or(0))
                    .then_with(|| b.days_waiting.cmp(&a.days_waiting))
            }
        };
        ord.then_with(|| b.date_utc.cmp(&a.date_utc)).then_with(|| a.case_key.cmp(&b.case_key))
    });
}

fn summary_json(all_cases: &[&Case], filtered: &[Case], coverage: &Value) -> Value {
    let mut tabs = BTreeMap::from([("all".to_string(), 0i64), ("invoices".to_string(), 0i64), ("requests".to_string(), 0i64), ("discussions".to_string(), 0i64)]);
    let mut statuses = BTreeMap::from([("active".to_string(), 0i64), ("snoozed".to_string(), 0i64), ("done".to_string(), 0i64), ("reopened".to_string(), 0i64)]);
    for case in all_cases {
        let is_open = matches!(case.effective_status.as_str(), "active" | "reopened");
        if is_open {
            *tabs.entry("all".into()).or_insert(0) += 1;
            *tabs.entry(case.tab.clone()).or_insert(0) += 1;
        }
        *statuses.entry(match case.effective_status.as_str() { "reopened" => "reopened".to_string(), "snoozed" => "snoozed".to_string(), "done" => "done".to_string(), _ => "active".to_string() }).or_insert(0) += 1;
    }
    let mut unique: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for case in filtered {
        for inv in &case.confirmed_invoices {
            *unique.entry(inv.reference.clone()).or_default().entry(inv.currency.clone()).or_insert(0) += inv.total_minor;
        }
    }
    let mut confirmed_by_currency: BTreeMap<String, i64> = BTreeMap::new();
    for currencies in unique.values() {
        for (currency, total) in currencies { *confirmed_by_currency.entry(currency.clone()).or_insert(0) += *total; }
    }
    json!({
        "tabs": tabs,
        "statuses": statuses,
        "confirmedInvoicesByCurrency": confirmed_by_currency,
        "amountUnit": "integer_minor_units",
        "isRevenue": false,
        "filteredCount": filtered.len(),
        "coverage": coverage,
    })
}

fn filter_options(db: &Connection, ctx: &RawContext) -> Result<Value, String> {
    let mut managers = Vec::new();
    if let Ok(mut stmt) = db.prepare("SELECT id,name,active FROM crm_managers ORDER BY name,id") {
        if let Ok(rows) = stmt.query_map([], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "active": r.get::<_, bool>(2)?}))) {
            for row in rows.flatten() { managers.push(row); }
        }
    }
    let organizations: Vec<Value> = ctx.catalog.by_id.values().filter(|o| o.active).map(|o| json!({"id": o.id, "name": o.name, "inn": o.inn, "managerId": o.manager_id, "managerName": o.manager_name})).collect();
    let mut accounts = BTreeSet::new();
    let mut currencies = BTreeSet::new();
    for fact in &ctx.facts {
        accounts.extend(fact.account_keys.iter().cloned());
        if let Some(currency) = &fact.currency { currencies.insert(currency.clone()); }
    }
    Ok(json!({"accounts": accounts, "managers": managers, "organizations": organizations, "currencies": currencies}))
}

// Retain the derived cases, not the full mail/thread working set, in memory.
#[derive(Clone)]
struct ControlSnapshot {
    now: i64,
    catalog: OrgCatalog,
    all: Vec<Case>,
    options: Value,
    coverage: Value,
}

fn build_control_snapshot(db: &Connection, now: i64) -> Result<ControlSnapshot, String> {
    let ctx = load_context(db)?;
    let raw = build_raw_cases(db, &ctx, now)?;
    let all = apply_decisions(db, &ctx, raw, now)?;
    let options = filter_options(db, &ctx)?;
    Ok(ControlSnapshot { now, catalog: ctx.catalog, all, options, coverage: ctx.control_coverage })
}

fn filter_snapshot(snapshot: &ControlSnapshot, filter: &ControlFilter) -> Result<Value, String> {
    let date_from = match filter.date_from.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(value) => Some(date_to_unix_utc(value).ok_or_else(|| "Некорректная дата начала периода".to_string())?),
        None => None,
    };
    let date_to = match filter.date_to.as_deref().filter(|v| !v.trim().is_empty()) {
        Some(value) => Some(date_to_unix_utc(value).ok_or_else(|| "Некорректная дата окончания периода".to_string())? + 86_399),
        None => None,
    };
    if let (Some(from), Some(to)) = (date_from, date_to) {
        if from > to { return Err("Дата начала периода позже даты окончания".into()); }
    }
    let all = &snapshot.all;
    let status_base: Vec<&Case> = all.iter().filter(|c| matches_scope(c, filter, false, false, date_from, date_to)).collect();
    if filter.count_only {
        if !filter.include_mail_markers { return Ok(json!({"count": status_base.len()})); }
        // Only the actual action/source message gets a marker, not every
        // message in a conversation or every message from an organization.
        let mut markers: BTreeMap<i64, (&Case, usize)> = BTreeMap::new();
        for &case in &status_base {
            if !matches!(case.effective_status.as_str(), "active" | "reopened") {continue;}
            let source = if matches!(case.reason_code.as_str(), "no_outgoing_response_after_request" | "client_followup_without_reply") {
                case.primary_message.as_ref().or(case.latest_message.as_ref())
            } else {case.latest_message.as_ref().or(case.primary_message.as_ref())};
            let Some(id) = source.and_then(|m| m.local_id) else {continue;};
            let entry = markers.entry(id).or_insert((case,0));
            entry.1 += 1;
            let rank = |c: &Case| (c.priority["score"].as_i64().unwrap_or(0), c.days_waiting, c.date_utc);
            if rank(case)>rank(entry.0) {entry.0=case;}
        }
        let markers: Vec<Value> = markers.into_iter().map(|(id,(case,count))|json!({
            "mailId":id,"caseKey":case.case_key,"title":case.title,"level":case.priority["level"],"count":count
        })).collect();
        return Ok(json!({"count":status_base.len(),"mailMarkers":markers}));
    }
    let mut filtered: Vec<Case> = status_base.iter().map(|c| (*c).clone()).collect();
    sort_cases(&mut filtered, filter.sort.as_deref());
    let scoped: Vec<&Case> = all.iter().filter(|c| matches_scope(c, filter, true, true, date_from, date_to)).collect();
    let summary = summary_json(&scoped, &filtered, &snapshot.coverage);
    let cases: Vec<Value> = filtered.iter().map(|c| c.to_json(&snapshot.catalog)).collect();
    Ok(json!({
        "filter": filter,
        "now": snapshot.now,
        "summary": summary,
        "cases": cases,
        "filterOptions": snapshot.options,
        "counts": {
            "totalDerived": all.len(),
            "returned": filtered.len(),
        },
        "note": "Локальный контроль по существующим коммерческим документам, CRM-связям и тредам писем. Отсутствие ответа не означает отсутствие оплаты; счета не являются выручкой; AI-результаты не меняют статусы автоматически.",
    }))
}

#[allow(dead_code)]
pub(super) fn list_cases(db: &Connection, filter: &ControlFilter, now: i64) -> Result<Value, String> {
    filter_snapshot(&build_control_snapshot(db, now)?, filter)
}

// A snapshot is valid while its transactional source revision matches.
// A clock tick changes priority/snooze state, not the commercial graph.
type CachedControl = (std::path::PathBuf, String, std::sync::Arc<ControlSnapshot>);
static CONTROL_CACHE: std::sync::Mutex<Option<CachedControl>> = std::sync::Mutex::new(None);
static CONTROL_REBUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn clock_update_needed(snapshot:&ControlSnapshot,now:i64)->bool {
    now < snapshot.now || now.saturating_sub(snapshot.now)>=60 ||
    snapshot.all.iter().any(|case|case.effective_status=="snoozed" && case.snoozed_until.is_some_and(|until|until<=now))
}

fn update_snapshot_clock(snapshot:&ControlSnapshot,now:i64)->ControlSnapshot {
    let mut result=snapshot.clone();
    result.now=now;
    for case in &mut result.all {
        let days=if case.date_utc>0 {now.saturating_sub(case.date_utc).max(0)/86_400}else{0};
        case.days_waiting=days;
        (case.priority,case.due_state)=priority_for(&case.case_type,days,case.due_date.as_deref(),now);
        if case.stored_status.as_deref()==Some("snoozed") && !case.reopened {
            if case.snoozed_until.unwrap_or(0)>now {
                case.effective_status="snoozed".into();
                case.status_reason=None;
            }else{
                case.effective_status="active".into();
                case.status_reason=Some("snooze_expired".into());
            }
        }
    }
    result
}

fn available_control_snapshot(path:&std::path::Path,revision:&str)->Result<Option<std::sync::Arc<ControlSnapshot>>,String> {
    let cache=CONTROL_CACHE.lock().map_err(|e|e.to_string())?;
    Ok(cache.as_ref().filter(|(key,saved,_)|key.as_path()==path && saved==revision).map(|(_,_,snapshot)|std::sync::Arc::clone(snapshot)))
}

// Call while holding the serialized rebuild lock. Read generation and data
// under one transaction; publish only that generation. A subsequent commit
// invalidates it, including commits from a different SQLite connection.
fn rebuild_or_reuse(db:&Connection,path:&std::path::Path,now:i64)->Result<std::sync::Arc<ControlSnapshot>,String>{
    let tx=db.unchecked_transaction().map_err(|e|e.to_string())?;
    let revision=super::commercial_memory::control_revision(&tx)?;
    let snapshot=if let Some(cached)=available_control_snapshot(path,&revision)? {
        if clock_update_needed(&cached,now) {std::sync::Arc::new(update_snapshot_clock(&cached,now))}
        else{cached}
    }else{
        std::sync::Arc::new(build_control_snapshot(&tx,now)?)
    };
    tx.commit().map_err(|e|e.to_string())?;
    *CONTROL_CACHE.lock().map_err(|e|e.to_string())?=Some((path.to_path_buf(),revision,std::sync::Arc::clone(&snapshot)));
    Ok(snapshot)
}

fn get_control_snapshot(path:&std::path::Path,_filter:&ControlFilter)->Result<std::sync::Arc<ControlSnapshot>,String>{
    let db=super::open_cache(path)?;
    let revision=super::commercial_memory::control_revision(&db)?;
    let now=unix_now();
    if let Some(snapshot)=available_control_snapshot(path,&revision)? {
        if !clock_update_needed(&snapshot,now){return Ok(snapshot);}
    }
    let _rebuild=CONTROL_REBUILD.lock().map_err(|e|e.to_string())?;
    rebuild_or_reuse(&db,path,unix_now())
}

// Only warm control after it has actually been used in this session.
// Avoid forcing a first full build on users who never open control, and
// never queue behind an interactive rebuild or mutation.
pub(super) fn refresh_used_control(db:&Connection,path:&std::path::Path)->Result<(),String>{
    if super::mail_sync::background_yield(){return Ok(());}
    let used=CONTROL_CACHE.lock().map_err(|e|e.to_string())?.as_ref().is_some_and(|(key,_,_)|key.as_path()==path);
    if !used{return Ok(());}
    let revision=super::commercial_memory::control_revision(db)?;
    let now=unix_now();
    if available_control_snapshot(path,&revision)?.is_some_and(|s|!clock_update_needed(&s,now)){return Ok(());}
    let Ok(_rebuild)=CONTROL_REBUILD.try_lock() else{return Ok(());};
    rebuild_or_reuse(db,path,now)?;
    Ok(())
}

pub(super) fn task_source_message(db: &Connection, id: &str) -> Result<Value, String> {
    let ids = BTreeSet::from([id.to_string()]);
    let messages = load_messages(db, &ids)?;
    Ok(messages.get(id).map(Msg::public).unwrap_or(Value::Null))
}

fn find_case(db: &Connection, case_key: &str, now: i64) -> Result<(RawContext, Case), String> {
    let ctx = load_context(db)?;
    let raw = build_raw_cases(db, &ctx, now)?;
    let all = apply_decisions(db, &ctx, raw, now)?;
    let case = all.into_iter().find(|c| c.case_key == case_key).ok_or_else(|| "Контрольный вопрос больше не актуален".to_string())?;
    Ok((ctx, case))
}

pub(super) fn update_case(db: &Connection, case_key: &str, action: &str, snooze_until: Option<i64>, note: Option<&str>, now: i64) -> Result<Value, String> {
    let (_, case) = find_case(db, case_key, now)?;
    match action {
        "done" => {
            db.execute(
                "INSERT INTO control_cases(case_key,status,snoozed_until,event_fingerprint,note,updated_at) VALUES(?1,'done',NULL,?2,?3,?4)
                 ON CONFLICT(case_key) DO UPDATE SET status='done',snoozed_until=NULL,event_fingerprint=excluded.event_fingerprint,note=excluded.note,updated_at=excluded.updated_at",
                params![case_key, case.event_fingerprint, note, now],
            ).map_err(|e| e.to_string())?;
        }
        "snooze" => {
            let until = snooze_until.unwrap_or(now + 7 * 86_400).clamp(now + 3_600, now + 90 * 86_400);
            db.execute(
                "INSERT INTO control_cases(case_key,status,snoozed_until,event_fingerprint,note,updated_at) VALUES(?1,'snoozed',?2,?3,?4,?5)
                 ON CONFLICT(case_key) DO UPDATE SET status='snoozed',snoozed_until=excluded.snoozed_until,event_fingerprint=excluded.event_fingerprint,note=excluded.note,updated_at=excluded.updated_at",
                params![case_key, until, case.event_fingerprint, note, now],
            ).map_err(|e| e.to_string())?;
        }
        "restart" | "active" => {
            db.execute(
                "INSERT INTO control_cases(case_key,status,snoozed_until,event_fingerprint,note,updated_at) VALUES(?1,'active',NULL,?2,?3,?4)
                 ON CONFLICT(case_key) DO UPDATE SET status='active',snoozed_until=NULL,event_fingerprint=excluded.event_fingerprint,note=excluded.note,updated_at=excluded.updated_at",
                params![case_key, case.event_fingerprint, note, now],
            ).map_err(|e| e.to_string())?;
        }
        _ => return Err("Неизвестное действие контроля".into()),
    }
    Ok(json!({"ok": true, "caseKey": case_key, "action": action}))
}

pub(super) fn set_link_decision(db: &Connection, case_key: &str, organization_id: i64, decision: &str, note: Option<&str>, now: i64) -> Result<Value, String> {
    if !matches!(decision, "confirmed" | "rejected") { return Err("Некорректное решение по связи".into()); }
    let (ctx, case) = find_case(db, case_key, now)?;
    if !ctx.catalog.by_id.contains_key(&organization_id) { return Err("Организация не найдена".into()); }
    if !case.candidate_orgs.contains(&organization_id) { return Err("Организация не является кандидатом для этого вопроса".into()); }
    db.execute(
        "INSERT INTO control_link_decisions(case_key,target_type,target_key,decision,note,updated_at) VALUES(?1,'organization',?2,?3,?4,?5)
         ON CONFLICT(case_key,target_type,target_key) DO UPDATE SET decision=excluded.decision,note=excluded.note,updated_at=excluded.updated_at",
        params![case_key, organization_id.to_string(), decision, note, now],
    ).map_err(|e| e.to_string())?;
    Ok(json!({"ok": true, "caseKey": case_key, "organizationId": organization_id, "decision": decision}))
}

fn body_excerpt(db: &Connection, msg: &Msg) -> String {
    let text: Option<String> = db.query_row(
        "SELECT b.payload FROM local_mail lm JOIN bodies b ON b.account=lm.account AND b.folder=lm.folder AND b.validity=lm.validity AND b.uid=lm.uid WHERE lm.account=?1 AND lm.folder=?2 AND lm.validity=?3 AND lm.uid=?4 LIMIT 1",
        params![msg.account_key, msg.folder, msg.validity, msg.uid], |r| r.get(0),
    ).optional().ok().flatten();
    let raw = text.and_then(|p| serde_json::from_str::<Value>(&p).ok()).and_then(|v| v.get("text").and_then(|t| t.as_str()).map(str::to_string)).unwrap_or_else(|| msg.preview.clone());
    let trimmed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    trimmed.chars().take(300).collect()
}

fn ai_input_for_case(db: &Connection, case: &Case, ctx: &RawContext) -> Value {
    let mut recent: Vec<&Msg> = case.messages.iter().collect();
    recent.sort_by(|a, b| a.date_utc.cmp(&b.date_utc));
    let selected: Vec<&Msg> = recent.into_iter().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
    let messages: Vec<Value> = selected.into_iter().map(|m| json!({
        "direction": m.direction,
        "date": if m.date_utc > 0 { date_from_unix_utc(m.date_utc) } else { String::new() },
        "subject": m.subject.chars().take(200).collect::<String>(),
        "excerpt": body_excerpt(db, m),
    })).collect();
    let org = case.organization_id.and_then(|id| ctx.catalog.by_id.get(&id));
    let candidates: Vec<Value> = case.candidate_orgs.iter().map(|id| {
        let o = ctx.catalog.by_id.get(id);
        json!({"name": o.and_then(|o| o.name.clone()), "inn": o.map(|o| o.inn.clone())})
    }).collect();
    json!({
        "case": {
            "caseKey": case.case_key,
            "type": case.case_type,
            "tab": case.tab,
            "reasonCode": case.reason_code,
            "title": case.title,
            "daysWaiting": case.days_waiting,
            "dueDate": case.due_date,
            "priority": case.priority,
            "status": case.effective_status,
            "organization": {
                "name": org.and_then(|o| o.name.clone()).or_else(|| case.organization_name.clone()),
                "inn": org.map(|o| o.inn.clone()).or_else(|| case.organization_inn.clone()),
                "linkStatus": case.link_status,
                "candidates": candidates,
            },
            "managerName": case.manager_name,
            "confirmedInvoices": case.confirmed_invoices.iter().map(|i| json!({"number": i.number, "currency": i.currency, "totalMinor": i.total_minor, "invoiceDate": i.invoice_date})).collect::<Vec<_>>(),
            "totalsByCurrency": case.totals_by_currency,
            "documentCount": case.documents.len(),
            "isRevenue": false,
            "paymentStatusKnown": false,
        },
        "messages": messages,
    })
}

pub(super) fn ai_analyze_case(db: &Connection, case_key: &str, force: bool, now: i64) -> Result<Value, String> {
    let (ctx, case) = find_case(db, case_key, now)?;
    let input = ai_input_for_case(db, &case, &ctx);
    let result = crate::ai::control_report_with_transport(db, &crate::ai::CurlTransport, None, &input, force)?;
    Ok(json!({"caseKey": case_key, "input": input, "result": result}))
}

#[tauri::command(async)]
pub(super) fn control_list(filter: Option<ControlFilter>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let path = super::cache_path(&app_handle)?;
    let filter = filter.unwrap_or_default();
    let snapshot = get_control_snapshot(&path, &filter)?;
    filter_snapshot(&snapshot, &filter)
}

#[tauri::command(async)]
pub(super) fn control_update(case_key: String, action: String, snooze_until: Option<i64>, note: Option<String>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    let _rebuild = CONTROL_REBUILD.lock().map_err(|e| e.to_string())?;
    let result = update_case(&db, &case_key, &action, snooze_until, note.as_deref(), unix_now());
    *CONTROL_CACHE.lock().map_err(|e| e.to_string())? = None;
    result
}

#[tauri::command(async)]
pub(super) fn control_link_decision(case_key: String, organization_id: i64, decision: String, note: Option<String>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    let _rebuild = CONTROL_REBUILD.lock().map_err(|e| e.to_string())?;
    let result = set_link_decision(&db, &case_key, organization_id, &decision, note.as_deref(), unix_now());
    *CONTROL_CACHE.lock().map_err(|e| e.to_string())? = None;
    result
}

#[tauri::command(async)]
pub(super) fn control_ai_analyze(case_key: String, force: Option<bool>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    ai_analyze_case(&db, &case_key, force.unwrap_or(false), unix_now())
}

#[tauri::command(async)]
pub(super) fn control_task_obligations(case_key:String,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let (_,case)=find_case(&db,&case_key,unix_now())?;
    let latest=case.messages.iter().max_by_key(|m|m.date_utc).ok_or("Нет сообщений")?;
    if latest.date_utc<=0 || !latest.outgoing || case.messages.iter().any(|m|m.date_utc==latest.date_utc&&m.message_id!=latest.message_id){
        return Err("Последнее сообщение не является однозначно определённым исходящим. Проверьте переписку вручную.".into());
    }
    let raw:Option<String>=db.query_row("SELECT payload FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![latest.account_key,latest.folder,latest.validity,latest.uid],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    let body=raw.and_then(|s|serde_json::from_str::<Value>(&s).ok()).and_then(|v|v["text"].as_str().map(str::to_string)).unwrap_or_default();
    let text=super::split_mail_text(&body).into_iter().filter(|s|s.kind=="body").map(|s|s.text).collect::<Vec<_>>().join("\n");
    if text.trim().is_empty(){return Err("Нет локального текста последнего письма. Откройте его и повторите.".into());}
    let input=json!({"text":text.chars().take(5000).collect::<String>()});
    let mut result=crate::ai::task_obligations_with_transport(&db,&crate::ai::CurlTransport,&input)?;
    result["sourceMessageId"]=json!(latest.message_id);
    Ok(result)
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection { super::super::open_cache(std::path::Path::new(":memory:")).unwrap() }

    fn acct(login: &str) -> String { serde_json::json!(["imap.example.test", 993, login]).to_string() }

    fn seed_orgs(db: &Connection) {
        db.execute("INSERT OR IGNORE INTO crm_managers(id,name,active) VALUES(100,'Иван Менеджер',1)", []).unwrap();
        db.execute("INSERT OR IGNORE INTO crm_managers(id,name,active) VALUES(101,'Пётр Менеджер',1)", []).unwrap();
        for (id, inn, name, manager) in [
            (1_i64, "0000000000", "Внутренний поставщик", None),
            (2, "500100732259", "Покупатель А", Some(100_i64)),
            (3, "7728168971", "Покупатель Б", Some(101)),
        ] {
            db.execute("INSERT OR IGNORE INTO organizations(id,inn,name,manager_id) VALUES(?1,?2,?3,?4)", params![id, inn, name, manager]).unwrap();
        }
        db.execute("INSERT OR IGNORE INTO own_organizations(organization_id) VALUES(1)", []).unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    fn seed_msg(db: &Connection, account_key: &str, uid: i64, msg_id: &str, from: &str, date_utc: i64, subject: &str, header_id: &str, in_reply: &str, references: &str, folder: &str, thread_keys: &[&str], body: &str) -> i64 {
        let login = account_login(account_key).unwrap_or_default();
        let raw = format!("From: {from}\r\nTo: {login}\r\nSubject: {subject}\r\n\r\n{body}").into_bytes();
        db.execute("INSERT OR IGNORE INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)", params![msg_id, account_key, raw]).unwrap();
        db.execute("INSERT OR IGNORE INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES(?1,?2,1,?3,?2,0,?4)", params![account_key, folder, uid, date_utc]).unwrap();
        let local_id: i64 = db.query_row("SELECT id FROM local_mail WHERE account=?1 AND folder=?2 AND validity=1 AND uid=?3", params![account_key, folder, uid], |r| r.get(0)).unwrap();
        let payload = json!({
            "local_id": local_id, "account": login, "folder": folder, "validity": 1, "uid": uid,
            "subject": subject, "sender": from, "address": from, "date": "2026-02-01T10:00:00Z",
            "message_id": header_id, "in_reply_to": in_reply, "references": references,
            "preview": body.chars().take(120).collect::<String>(), "unread": false, "starred": false,
        }).to_string();
        db.execute("INSERT OR IGNORE INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,?2,1,?3,?4,?5)", params![account_key, folder, uid, payload, date_utc]).unwrap();
        db.execute("INSERT OR IGNORE INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,?2,1,?3,?4)", params![account_key, folder, uid, msg_id]).unwrap();
        db.execute("INSERT OR IGNORE INTO bodies(account,folder,validity,uid,payload) VALUES(?1,?2,1,?3,?4)", params![account_key, folder, uid, json!({"text": body}).to_string()]).unwrap();
        for key in thread_keys {
            db.execute("INSERT OR IGNORE INTO mail_thread_keys(account,folder,validity,uid,thread_key) VALUES(?1,?2,1,?3,?4)", params![account_key, folder, uid, key]).unwrap();
        }
        local_id
    }

    fn add_document(db: &Connection, _account_key: &str, attachment_id: i64, msg_id: &str) -> i64 {
        db.execute("INSERT OR IGNORE INTO attachments(id,message_id,part_path,filename,mime_type,content) VALUES(?1,?2,'1','doc.pdf','application/pdf',x'00')", params![attachment_id, msg_id]).unwrap();
        db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment_id], |r| r.get(0)).unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_invoice(db: &Connection, invoice_id: i64, number: &str, revision_id: i64, buyer_id: i64, date: &str, currency: &str, total: i64, msg_id: &str, attachment_id: i64) {
        db.execute("INSERT OR IGNORE INTO invoices(id,supplier_id,number) VALUES(?1,1,?2)", params![invoice_id, number]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_revisions(id,invoice_id,buyer_id,invoice_date,content_fingerprint,currency,total_minor,vat_minor,supplier_inn) VALUES(?1,?2,?3,?4,?5,?6,?7,0,'7707083893')", params![revision_id, invoice_id, buyer_id, date, format!("fp-{invoice_id}-{revision_id}"), currency, total]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_items(revision_id,ordinal,code,name,quantity,unit,unit_price,total_minor,vat_rate,vat_minor) VALUES(?1,1,'00001','Товар','1','шт','100.00',?2,'0%',0)", params![revision_id, total]).unwrap();
        db.execute("INSERT OR IGNORE INTO invoice_sources(revision_id,message_id,attachment_id) VALUES(?1,?2,?3)", params![revision_id, msg_id, attachment_id]).unwrap();
    }

    fn insert_sales_doc(db: &Connection, account_key: &str, request_id: i64, document_id: i64, kind: &str, msg_id: &str, customer: &str, number: &str, inn: Option<&str>) -> i64 {
        db.execute("INSERT OR IGNORE INTO document_extractions(id,document_id,extractor,version,status) VALUES(?1,?2,'pdf','7','completed')", params![1000 + document_id, document_id]).unwrap();
        let fields = match inn {
            Some(inn) => json!([{"field": "inn", "value": inn}]).to_string(),
            None => "[]".to_string(),
        };
        db.execute("INSERT OR REPLACE INTO document_classifications(document_id,extraction_id,kind,confidence,reasons_json,fields_json,status,fingerprint,version) VALUES(?1,?2,?3,0.9,'[]',?4,'verified',?5,'1')", params![document_id, 1000 + document_id, kind, fields, format!("cfp-{document_id}")]).unwrap();
        db.execute("INSERT OR IGNORE INTO sales_requests(id,document_id,status,customer_name,external_number) VALUES(?1,?2,'draft',?3,?4)", params![request_id, document_id, customer, number]).unwrap();
        db.execute("INSERT OR IGNORE INTO sales_request_items(request_id,ordinal,raw_description,name,quantity,unit,attributes_json,confidence) VALUES(?1,1,'Товар','Товар','1','шт','{}',0.9)", [request_id]).unwrap();
        let extraction_id = 1000 + document_id;
        db.execute("INSERT INTO sales_request_sources(request_id,message_id,extraction_id) VALUES(?1,?2,?3)", params![request_id, msg_id, extraction_id]).unwrap();
        let _ = account_key;
        extraction_id
    }

    fn date(day: &str) -> i64 { date_to_unix_utc(day).unwrap() }
    fn at(day: &str, hour: i64) -> i64 { date(day) + hour * 3600 }

    #[test]
    fn waiting_priority_thresholds_are_explained() {
        let now = at("2026-02-20", 12);
        for (days, expected) in [(0, "low"), (6, "low"), (7, "medium"), (13, "medium"), (14, "high")] {
            let (priority, _) = priority_for("request_no_response", days, None, now);
            assert_eq!(priority["level"], expected);
            assert!(!priority["reasons"].as_array().unwrap().is_empty());
        }
        assert_eq!(priority_for("request_no_response", 0, Some("2026-02-19"), now).0["level"], "high");
    }

    #[test]
    fn commercial_analytics_keeps_proposal_links_inside_selected_scope() {
        let mut db=memory();
        seed_orgs(&db);
        let account=acct("alex@example.test");
        let day="2026-02-01";
        seed_msg(&db,&account,1,"linked-request","buyer@a.example.test",at(day,8),"Запрос","<request@example.test>","","","INBOX",&["request@example.test"],"Нужен товар");
        let doc=add_document(&db,&account,1,"linked-request");
        insert_sales_doc(&db,&account,1,doc,"request","linked-request","Покупатель А","R-1",Some("500100732259"));
        seed_msg(&db,&account,2,"linked-invoice","alex@example.test",at(day,9),"Re: Запрос","<invoice@example.test>","<request@example.test>","<request@example.test>","Sent",&["request@example.test"],"Счёт");
        db.execute("UPDATE headers SET payload=json_set(payload,'$.to',json_array('buyer@a.example.test')) WHERE account=?1 AND uid=2",[&account]).unwrap();
        add_document(&db,&account,2,"linked-invoice");
        insert_invoice(&db,1,"101",1,2,day,"RUB",100000,"linked-invoice",2);
        let mine=crate::commercial::analytics(&db,&crate::commercial::AnalyticsFilter{manager_id:Some(100),..Default::default()}).unwrap();
        assert_eq!(mine["metrics"]["requests"],1);
        assert_eq!(mine["metrics"]["requestsWithLinkedProposal"],1);
        assert_eq!(mine["metrics"]["linkedProposalCount"],1);
        let rows=mine["facts"].as_array().unwrap();
        let request=rows.iter().find(|f|f["reference"]=="sales_request:1").unwrap();
        assert_eq!(request["linkedProposals"][0]["proposalReference"],"invoice:1:101");
        let invoice=rows.iter().find(|f|f["reference"]=="invoice:1:101").unwrap();
        assert_eq!(invoice["linkedRequest"]["requestReference"],"sales_request:1");
        assert_eq!(mine["metrics"]["issuedInvoices"]["isRevenue"],false);
        let other=crate::commercial::analytics(&db,&crate::commercial::AnalyticsFilter{manager_id:Some(101),..Default::default()}).unwrap();
        assert_eq!(other["metrics"]["linkedProposalCount"],0);
        assert_eq!(other["facts"].as_array().unwrap().len(),0);
        // Persist the link using the real background projection builder.
        assert!(crate::commercial::refresh_proposal_projection(&mut db).unwrap());
        assert_eq!(crate::commercial_memory::saved_proposal_links(&db).unwrap().unwrap().len(),1);
        assert!(!crate::commercial::refresh_proposal_projection(&mut db).unwrap());
        let cached=crate::commercial::analytics(&db,&crate::commercial::AnalyticsFilter{manager_id:Some(100),..Default::default()}).unwrap();
        assert_eq!(cached["facts"],mine["facts"]);
        assert_eq!(cached["metrics"],mine["metrics"]);
        let cached_other=crate::commercial::analytics(&db,&crate::commercial::AnalyticsFilter{manager_id:Some(101),..Default::default()}).unwrap();
        assert_eq!(cached_other["metrics"]["linkedProposalCount"],0);
        // A corrected recipient invalidates the association before the
        // next background pass; stale links are never returned.
        db.execute("UPDATE headers SET payload=json_set(payload,'$.to',json_array('wrong@example.test')) WHERE account=?1 AND uid=2",[&account]).unwrap();
        assert!(crate::commercial_memory::saved_proposal_links(&db).unwrap().is_none());
        let corrected=crate::commercial::analytics(&db,&crate::commercial::AnalyticsFilter{manager_id:Some(100),..Default::default()}).unwrap();
        assert_eq!(corrected["metrics"]["linkedProposalCount"],0);
        assert_eq!(corrected["metrics"]["requests"],1);
    }

    #[test]
    fn control_clock_changes_snooze_and_priority_without_rebuilding_source_graph(){
        let db=memory();
        seed_orgs(&db);
        let account=acct("alex@example.test");
        let day="2026-02-01";
        seed_msg(&db,&account,1,"clock-request","buyer@a.example.test",at(day,8),"Запрос","<clock@example.test>","","","INBOX",&["clock@example.test"],"Просим счет");
        let doc=add_document(&db,&account,1,"clock-request");
        insert_sales_doc(&db,&account,1,doc,"request","clock-request","Покупатель А","CLOCK-1",Some("500100732259"));
        let now=at(day,12);
        let initial=build_control_snapshot(&db,now).unwrap();
        let key=initial.all.iter().find(|c|c.case_type=="request_no_response").unwrap().case_key.clone();
        let until=now+3600;
        update_case(&db,&key,"snooze",Some(until),Some("test"),now).unwrap();
        let saved=build_control_snapshot(&db,now).unwrap();
        let case=saved.all.iter().find(|c|c.case_key==key).unwrap();
        assert_eq!(case.effective_status,"snoozed");
        assert!(clock_update_needed(&saved,until));
        let next=update_snapshot_clock(&saved,until+14*86400);
        let next_case=next.all.iter().find(|c|c.case_key==key).unwrap();
        assert_eq!(next_case.effective_status,"active");
        assert_eq!(next_case.status_reason.as_deref(),Some("snooze_expired"));
        assert_eq!(next_case.event_fingerprint,case.event_fingerprint);
        assert_eq!(next_case.priority["level"],"high");
        assert_eq!(next_case.note.as_deref(),Some("test"));
        let fresh=build_control_snapshot(&db,next.now).unwrap();
        assert_eq!(filter_snapshot(&next,&ControlFilter::default()).unwrap(),filter_snapshot(&fresh,&ControlFilter::default()).unwrap());
    }

    #[test]
    fn proposal_links_require_specific_parent_customer_and_recipient() {
        let db=memory();
        let account=acct("alex@example.test");
        let other=acct("other@example.test");
        let day="2026-02-01";
        let customer="buyer@a.example.test";
        let own="alex@example.test";
        seed_msg(&db,&account,1,"req-a",customer,at(day,8),"Запрос","<a@example.test>","","","INBOX",&["a@example.test"],"Запрос A");
        seed_msg(&db,&account,2,"req-b",customer,at(day,9),"Запрос","<b@example.test>","<a@example.test>","<a@example.test>","INBOX",&["a@example.test","b@example.test"],"Запрос B");
        seed_msg(&db,&account,3,"sent-b",own,at(day,10),"Re: Запрос","<sent-b@example.test>","<b@example.test>","<a@example.test> <b@example.test>","Sent",&["a@example.test","b@example.test"],"Счёт B");
        seed_msg(&db,&account,4,"sent-wrong",own,at(day,11),"Re: Запрос","<wrong@example.test>","<a@example.test>","<a@example.test>","Sent",&["a@example.test"],"Другой адресат");
        seed_msg(&db,&account,5,"sent-independent",own,at(day,12),"Запрос","<independent@example.test>","","","Sent",&["independent@example.test"],"Счёт по звонку");
        seed_msg(&db,&other,1,"sent-other","other@example.test",at(day,13),"Re: Запрос","<other@example.test>","<a@example.test>","<a@example.test>","Sent",&["a@example.test"],"Другой аккаунт");
        for (acc,uid,recipient) in [(&account,3,customer),(&account,4,"wrong@example.test"),(&account,5,customer),(&other,1,customer)] {
            db.execute("UPDATE headers SET payload=json_set(payload,'$.to',json_array(?3)) WHERE account=?1 AND uid=?2",params![acc,uid,recipient]).unwrap();
        }
        let request=|reference:&str,id:&str,org:Option<i64>|json!({"reference":reference,"documentType":"request","direction":"incoming","included":true,"organizationId":org,"sourceMessages":[id]});
        let offer=|reference:&str,kind:&str,id:&str,org:i64|json!({"reference":reference,"documentType":kind,"direction":"outgoing_confirmed","included":true,"organizationId":org,"sourceMessages":[id]});
        let mut facts=vec![
            request("sales_request:1","req-a",Some(2)),
            request("sales_request:2","req-b",Some(2)),
            offer("invoice:1:101","payment_invoice","sent-b",2),
            offer("invoice:2:102","payment_invoice","sent-b",2),
            offer("sales_request:3","commercial_offer","sent-b",2),
            offer("invoice:3:103","payment_invoice","sent-wrong",2),
            offer("invoice:4:104","payment_invoice","sent-independent",2),
            offer("invoice:5:105","payment_invoice","sent-other",2),
            offer("invoice:6:106","payment_invoice","sent-b",3),
        ];
        let refs=facts.iter().collect::<Vec<_>>();
        let links=proposal_request_links(&db,&refs).unwrap();
        assert_eq!(links.len(),3);
        assert!(links.iter().all(|l|l["requestReference"]=="sales_request:2" && l["requestMessageId"]=="req-b" && l["proposalMessageId"]=="sent-b"));
        assert!(links.iter().any(|l|l["proposalReference"]=="invoice:1:101"));
        assert!(links.iter().any(|l|l["proposalReference"]=="invoice:2:102"));
        assert!(links.iter().any(|l|l["proposalReference"]=="sales_request:3"));
        // A second candidate on the same source, even with no known owner,
        // makes the association ambiguous and must not be hidden by filters.
        facts.push(request("sales_request:4","req-b",None));
        assert!(proposal_request_links(&db,&facts.iter().collect::<Vec<_>>()).unwrap().is_empty());
    }

    #[test]
    fn followup_uses_exact_parent_and_keeps_original_request_separate() {
        let db=memory();
        seed_orgs(&db);
        let account=acct("alex@example.test");
        let day="2026-02-01";
        seed_msg(&db,&account,1,"follow-root","buyer@a.example.test",at(day,8),"Запрос","<root@example.test>","","","INBOX",&["root@example.test"],"Просим счет");
        let doc=add_document(&db,&account,1,"follow-root");
        insert_sales_doc(&db,&account,1,doc,"request","follow-root","Покупатель А","F-1",Some("500100732259"));
        seed_msg(&db,&account,2,"follow-answer","alex@example.test",at(day,9),"Re: Запрос","<answer@example.test>","<root@example.test>","<root@example.test>","Sent",&["root@example.test","answer@example.test"],"Цена 21000");
        // New inference needs actual recipient evidence.
        db.execute("UPDATE headers SET payload=json_set(payload,'$.to',json('[\"buyer@a.example.test\"]')) WHERE account=?1 AND uid=2",[&account]).unwrap();
        seed_msg(&db,&account,3,"follow-photo","buyer@a.example.test",at(day,10),"Re: Запрос","<photo@example.test>","<answer@example.test>","<root@example.test> <answer@example.test>","INBOX",&["root@example.test","answer@example.test","photo@example.test"],"Еще фото, пожалуйста");
        let event=json!({"kind":"followup","parentHeader":"answer@example.test","sender":"buyer@a.example.test","requirements":[{"kind":"photo"}]});
        db.execute("INSERT INTO analysis_runs(message_id,provider,model,prompt_version,status,result_json) VALUES('follow-photo','local-rules','deterministic-rules',?1,'completed',?2)",params![crate::document_intel::MAIL_FOLLOWUP_PROMPT,event.to_string()]).unwrap();
        let now=at(day,12);
        let data=list_cases(&db,&ControlFilter::default(),now).unwrap();
        let cases=data["cases"].as_array().unwrap();
        assert!(!cases.iter().any(|c|c["caseKey"]=="request_no_response:sales_request:1"));
        let follow=cases.iter().find(|c|c["caseKey"]=="request_no_response:mail_followup:follow-photo").unwrap();
        assert_eq!(follow["factReference"],"sales_request:1");
        assert_eq!(follow["primaryMessage"]["messageId"],"follow-photo");
        assert_eq!(follow["reasonCode"],"client_followup_without_reply");
        assert!(follow["title"].as_str().unwrap().contains("фотографию"));
        // Unrelated replies in the same component cannot satisfy the new question.
        seed_msg(&db,&account,4,"wrong-answer","alex@example.test",at(day,11),"Re: Запрос","<wrong@example.test>","<root@example.test>","<root@example.test> <photo@example.test>","Sent",&["root@example.test","photo@example.test"],"Ответ на старый вопрос");
        let data=list_cases(&db,&ControlFilter::default(),now).unwrap();
        assert!(data["cases"].as_array().unwrap().iter().any(|c|c["caseKey"]=="request_no_response:mail_followup:follow-photo"));
        seed_msg(&db,&account,5,"photo-answer","alex@example.test",at(day,12),"Re: Запрос","<photo-answer@example.test>","<photo@example.test>","<root@example.test> <answer@example.test> <photo@example.test>","Sent",&["root@example.test","photo@example.test"],"Прикладываю");
        let data=list_cases(&db,&ControlFilter::default(),at(day,13)).unwrap();
        assert!(!data["cases"].as_array().unwrap().iter().any(|c|c["caseKey"]=="request_no_response:mail_followup:follow-photo"));
        let (sales,_)=canonical_sales(&db).unwrap();
        assert_eq!(sales.len(),1,"followup is not a new sale request");
    }

    #[test]
    fn reply_parent_does_not_treat_conversation_ancestors_as_answered() {
        assert_eq!(reply_parent("<second@example.test>", "<first@example.test> <second@example.test>"), Some("second@example.test".into()));
        assert_eq!(reply_parent("", "<first@example.test> <second@example.test>"), Some("second@example.test".into()));
        assert_eq!(reply_parent("<first@example.test> <second@example.test>", ""), None);
        assert_eq!(reply_parent("malformed", "<first@example.test>"), None);
        assert_eq!(reply_parent("", ""), None);
    }

    #[test]
    fn unrelated_activity_cannot_close_independent_requests_in_one_organization() {
        let db = memory();
        seed_orgs(&db);
        let account = acct("alex@example.test");
        let other_account = acct("other-manager@example.test");
        let day = "2026-02-01";
        let client = "buyer@a.example.test";
        let own = "alex@example.test";
        seed_msg(&db, &account, 1, "request-a", client, at(day, 8), "Запрос оборудования", "<req-a@example.test>", "", "", "INBOX", &["req-a@example.test"], "Нужен товар A");
        let doc_a = add_document(&db, &account, 1, "request-a");
        insert_sales_doc(&db, &account, 1, doc_a, "request", "request-a", "Покупатель А", "A-1", Some("500100732259"));
        // A second independent demand deliberately reuses both the subject and thread.
        seed_msg(&db, &account, 2, "request-b", client, at(day, 9), "Запрос оборудования", "<req-b@example.test>", "<req-a@example.test>", "<req-a@example.test>", "INBOX", &["req-a@example.test", "req-b@example.test"], "Нужен другой товар B");
        let doc_b = add_document(&db, &account, 2, "request-b");
        insert_sales_doc(&db, &account, 2, doc_b, "request", "request-b", "Покупатель А", "B-2", Some("500100732259"));
        seed_msg(&db, &account, 3, "reply-b", own, at(day, 10), "Re: Запрос оборудования", "<reply-b@example.test>", "<req-b@example.test>", "<req-a@example.test> <req-b@example.test>", "Sent", &["req-a@example.test", "req-b@example.test"], "Ответ на B");
        let invoice_doc = add_document(&db, &account, 3, "reply-b");
        insert_invoice(&db, 1, "101", 1, 2, day, "RUB", 50000, "reply-b", 3);
        assert!(invoice_doc > 0);
        // Same organization, same subject, but separate message.
        seed_msg(&db, &account, 4, "unrelated-in", client, at(day, 11), "Запрос оборудования", "<unrelated@example.test>", "", "", "INBOX", &["unrelated@example.test"], "Другой вопрос");
        seed_msg(&db, &account, 5, "unrelated-out", own, at(day, 12), "Re: Запрос оборудования", "<unrelated-out@example.test>", "<unrelated@example.test>", "<unrelated@example.test>", "Sent", &["unrelated@example.test"], "Другой ответ");
        // Even a forged/mis-associated exact reference in another account is insufficient.
        seed_msg(&db, &other_account, 1, "cross-account", "other-manager@example.test", at(day, 13), "Re: Запрос оборудования", "<cross@example.test>", "<req-a@example.test>", "<req-a@example.test>", "Sent", &["req-a@example.test"], "Другой аккаунт");
        for msg in ["request-a", "request-b", "reply-b", "unrelated-in", "unrelated-out", "cross-account"] {
            db.execute("INSERT OR IGNORE INTO organization_messages(organization_id,message_id) VALUES(2,?1)", [msg]).unwrap();
        }
        let now = at("2026-02-02", 12);
        let active = |db: &Connection| list_cases(db, &ControlFilter::default(), now).unwrap();
        let has = |data: &Value, key: &str| data["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == key);
        let initial = active(&db);
        assert!(has(&initial, "request_no_response:sales_request:1"), "A has no specific reply");
        assert!(!has(&initial, "request_no_response:sales_request:2"), "B was answered directly");
        assert!(has(&initial, "invoice_reaction:invoice:1:101"), "unrelated incoming mail does not establish reaction");
        let req = initial["cases"].as_array().unwrap().iter().find(|c| c["caseKey"] == "request_no_response:sales_request:1").unwrap();
        assert_eq!(req["primaryMessage"]["messageId"], "request-a");
        assert_ne!(req["latestMessage"]["messageId"], "unrelated-out");

        // An accepted local SMTP operation referring to B must not answer A
        // merely because A appears earlier in References.
        let smtp_key = format!("smtp:{account}");
        let raw_b = b"From: alex@example.test\r\nTo: buyer@a.example.test\r\nIn-Reply-To: <req-b@example.test>\r\nReferences: <req-a@example.test> <req-b@example.test>\r\n\r\nReply B";
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,created_at) VALUES('reply-b-local',?1,?2,'accepted',?3)", params![smtp_key, &raw_b[..], at(day, 14)]).unwrap();
        assert!(has(&active(&db), "request_no_response:sales_request:1"));
        // A directly matching reference sent to the wrong recipient is not evidence.
        let wrong = b"From: alex@example.test\r\nTo: unrelated@example.test\r\nIn-Reply-To: <req-a@example.test>\r\n\r\nWrong recipient";
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,created_at) VALUES('wrong-recipient',?1,?2,'accepted',?3)", params![smtp_key, &wrong[..], at(day, 15)]).unwrap();
        assert!(has(&active(&db), "request_no_response:sales_request:1"));
        // A correct reply stored in IMAP independently closes only A.
        seed_msg(&db, &account, 6, "reply-a", own, at(day, 16), "Re: Запрос оборудования", "<reply-a@example.test>", "<req-a@example.test>", "<req-a@example.test>", "Sent", &["req-a@example.test"], "Ответ на A");
        assert!(!has(&active(&db), "request_no_response:sales_request:1"));
        // A correct client reaction to the actual invoice closes its waiting case.
        seed_msg(&db, &account, 7, "invoice-reply", client, at(day, 17), "Re: Запрос оборудования", "<invoice-reply@example.test>", "<reply-b@example.test>", "<req-a@example.test> <req-b@example.test> <reply-b@example.test>", "INBOX", &["req-a@example.test", "req-b@example.test", "reply-b@example.test"], "Уточните оплату по счету");
        assert!(!has(&active(&db), "invoice_reaction:invoice:1:101"));
    }

    #[test]
    fn control_cases_reactions_threads_ambiguity_statuses_ai_and_currencies() {
        let db = memory();
        seed_orgs(&db);
        let account = acct("alex@example.test");
        // Invoice 101 to Buyer A: no incoming reaction. Same-subject mail from another sender is NOT linked.
        seed_msg(&db, &account, 1, "m-inv101", "alex@example.test", at("2026-02-01", 12), "Счёт 101", "<inv101@example.test>", "", "", "Sent", &["inv101@example.test"], "Счёт во вложении");
        let doc1 = add_document(&db, &account, 1, "m-inv101");
        insert_invoice(&db, 1, "101", 1, 2, "2026-02-01", "RUB", 100000, "m-inv101", 1);
        seed_msg(&db, &account, 2, "m-other", "other@example.test", at("2026-02-05", 12), "Re: Счёт 101", "<other@example.test>", "", "", "INBOX", &["other@example.test"], "Я не из этой организации");
        // Invoice 102 to Buyer B: client replied in the same thread by Message-ID/In-Reply-To -> open discussion.
        seed_msg(&db, &account, 3, "m-inv102", "alex@example.test", at("2026-02-02", 12), "Счёт 102", "<inv102@example.test>", "", "", "Sent", &["inv102@example.test"], "Счёт во вложении");
        add_document(&db, &account, 2, "m-inv102");
        insert_invoice(&db, 2, "102", 2, 3, "2026-02-02", "USD", 5000, "m-inv102", 2);
        seed_msg(&db, &account, 4, "m-reply102", "client@b.example.test", at("2026-02-04", 12), "Re: Счёт 102", "<reply102@example.test>", "<inv102@example.test>", "<inv102@example.test>", "INBOX", &["inv102@example.test"], "Уточните условия оплаты");
        // Request 1 from Buyer B: incoming, no outgoing response; same-subject outgoing to another address is not a response.
        seed_msg(&db, &account, 5, "m-req1", "client@b.example.test", at("2026-02-03", 10), "Заявка 1", "<req1@example.test>", "", "", "INBOX", &["req1@example.test"], "Нужен товар");
        let reqdoc1 = add_document(&db, &account, 3, "m-req1");
        insert_sales_doc(&db, &account, 1, reqdoc1, "request", "m-req1", "Покупатель Б", "R-1", Some("7728168971"));
        seed_msg(&db, &account, 6, "m-other-out", "alex@example.test", at("2026-02-04", 9), "Re: Заявка 1", "<otherout@example.test>", "", "", "Sent", &["otherout@example.test"], "Ответ другому адресату");
        // Request 2: unknown INN, but same thread has earlier verified links to two different organizations -> manual confirmation required.
        seed_msg(&db, &account, 7, "m-amb-a", "a@client.example.test", at("2026-01-30", 10), "Заявка A", "<amba@example.test>", "", "", "INBOX", &["amb1@example.test"], "Раннее письмо A");
        seed_msg(&db, &account, 8, "m-amb-b", "b@client.example.test", at("2026-01-31", 10), "Заявка B", "<ambb@example.test>", "", "", "INBOX", &["amb1@example.test"], "Раннее письмо B");
        seed_msg(&db, &account, 9, "m-req2", "unknown@example.test", at("2026-02-06", 10), "Заявка без ИНН", "<req2@example.test>", "", "", "INBOX", &["amb1@example.test"], "Нужен товар");
        db.execute("INSERT OR IGNORE INTO organization_messages(organization_id,message_id) VALUES(2,'m-amb-a')", []).unwrap();
        db.execute("INSERT OR IGNORE INTO organization_messages(organization_id,message_id) VALUES(3,'m-amb-b')", []).unwrap();
        let reqdoc2 = add_document(&db, &account, 4, "m-req2");
        insert_sales_doc(&db, &account, 2, reqdoc2, "request", "m-req2", "Неизвестный заказчик", "R-2", None);
        // Outgoing offer to Buyer A with no incoming response -> open commercial question.
        seed_msg(&db, &account, 10, "m-offer1", "alex@example.test", at("2026-02-07", 10), "КП 55", "<offer1@example.test>", "", "", "Sent", &["offer1@example.test"], "Коммерческое предложение");
        let offdoc = add_document(&db, &account, 5, "m-offer1");
        insert_sales_doc(&db, &account, 3, offdoc, "commercial_offer", "m-offer1", "Покупатель А", "55", Some("500100732259"));

        let now = at("2026-02-20", 12);
        let active = list_cases(&db, &ControlFilter::default(), now).unwrap();
        let cases = active["cases"].as_array().unwrap();
        let find = |key: &str| cases.iter().find(|c| c["caseKey"] == key).cloned();
        let inv_case = find("invoice_reaction:invoice:1:101").expect("invoice without reaction");
        assert_eq!(inv_case["tab"], "invoices");
        assert_eq!(inv_case["organizationId"], 2);
        assert_eq!(inv_case["managerName"], "Иван Менеджер");
        assert_eq!(inv_case["totalsByCurrency"]["RUB"], 100000);
        assert_eq!(inv_case["isRevenue"], false);
        assert_eq!(inv_case["paymentStatusKnown"], false);
        assert_eq!(inv_case["daysWaiting"], 19);
        assert_eq!(inv_case["priority"]["level"], "high");
        assert_eq!(inv_case["documents"][0]["attachmentId"], 1);
        assert_eq!(inv_case["documents"][0]["documentId"], doc1);
        assert_eq!(active["summary"]["confirmedInvoicesByCurrency"]["RUB"], 100000);
        assert!(find("invoice_reaction:invoice:2:102").is_none(), "invoice 102 has a same-thread client reply");
        assert_eq!(active["summary"]["confirmedInvoicesByCurrency"]["USD"], 5000, "currencies are kept separate and invoices are not double counted");
        let discussion_inv = cases.iter().find(|c| c["tab"] == "discussions" && c["type"] == "open_discussion" && c["confirmedInvoices"].as_array().map(|a| a.iter().any(|i| i["reference"] == "invoice:2:102")).unwrap_or(false)).expect("discussion after invoice reply");
        assert_eq!(discussion_inv["organizationId"], 3);
        assert_eq!(discussion_inv["totalsByCurrency"]["USD"], 5000);
        assert_eq!(discussion_inv["latestMessage"]["direction"], "incoming");
        assert_eq!(discussion_inv["conversation"]["messageCount"], 2);
        assert!(discussion_inv["reason"].as_str().unwrap().contains("не означает отсутствие оплаты"));

        let req_case = find("request_no_response:sales_request:1").expect("request without response");
        assert_eq!(req_case["tab"], "requests");
        assert_eq!(req_case["organizationId"], 3);
        assert_eq!(req_case["managerName"], "Пётр Менеджер");
        assert_eq!(req_case["daysWaiting"], 17);
        assert!(req_case["totalsByCurrency"].as_object().unwrap().is_empty());
        assert_eq!(req_case["documents"][0]["attachmentId"], 3);
        assert_eq!(req_case["primaryMessage"]["messageId"], "m-req1");
        assert!(req_case["primaryMessage"]["header"]["local_id"].as_i64().unwrap() > 0);
        assert_eq!(req_case["primaryMessage"]["header"]["local_folder"], "INBOX");
        // A reply exists only in the SMTP journal, not in IMAP.
        let raw = b"From: alex@example.test\r\nTo: client@b.example.test\r\nMessage-ID: <local-reply@example.test>\r\nIn-Reply-To: <req1@example.test>\r\nReferences: <req1@example.test>\r\nSubject: Re: request\r\n\r\nReply";
        let smtp_key = format!("smtp:{account}");
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,created_at) VALUES('control-reply',?1,?2,'uncertain',?3)", params![smtp_key, &raw[..], at("2026-02-03", 11)]).unwrap();
        let still_open = |db: &Connection| list_cases(db, &ControlFilter::default(), now).unwrap()["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == "request_no_response:sales_request:1");
        for status in ["queued", "sending", "failed", "uncertain", "accepted", "append_pending", "synced"] {
            db.execute("UPDATE outgoing_operations SET status=?1 WHERE operation_id='control-reply'", [status]).unwrap();
            assert_eq!(still_open(&db), !matches!(status, "accepted" | "append_pending" | "synced"), "{status}");
        }
        db.execute("DELETE FROM outgoing_operations WHERE operation_id='control-reply'", []).unwrap();
        let snapshot = build_control_snapshot(&db, now).unwrap();
        let count = filter_snapshot(&snapshot, &ControlFilter { count_only: true, ..Default::default() }).unwrap();
        assert_eq!(count["count"].as_u64().unwrap() as usize, cases.len());
        let reopened_view = filter_snapshot(&snapshot, &ControlFilter::default()).unwrap();
        assert_eq!(reopened_view["cases"], active["cases"]);
        assert_eq!(reopened_view["now"], now);
        let requests = filter_snapshot(&snapshot, &ControlFilter { tab: Some("requests".into()), ..Default::default() }).unwrap();
        assert!(requests["cases"].as_array().unwrap().iter().all(|c| c["tab"] == "requests"));
        let mine = list_cases(&db, &ControlFilter { manager_names: Some(vec!["иван менеджер".into()]), ..Default::default() }, now).unwrap();
        let mine_cases = mine["cases"].as_array().unwrap();
        assert!(!mine_cases.is_empty());
        assert!(mine_cases.iter().all(|c| c["managerName"] == "Иван Менеджер"));
        assert_eq!(mine["summary"]["tabs"]["all"].as_u64().unwrap() as usize, mine_cases.len());
        assert_eq!(mine["summary"]["tabs"]["requests"], 0);
        let mine_ids = filter_snapshot(&snapshot,&ControlFilter{manager_ids:Some(vec![100]),..Default::default()}).unwrap();
        assert_eq!(mine_ids["cases"],mine["cases"]);
        let empty_scope = filter_snapshot(&snapshot,&ControlFilter{manager_ids:Some(vec![]),count_only:true,include_mail_markers:true,..Default::default()}).unwrap();
        assert_eq!(empty_scope["count"],0);
        assert_eq!(empty_scope["mailMarkers"],json!([]));
        let request_marker_filter=ControlFilter{manager_ids:Some(vec![101]),count_only:true,include_mail_markers:true,query:Some("request_no_response:sales_request:1".into()),..Default::default()};
        let marker=filter_snapshot(&snapshot,&request_marker_filter).unwrap();
        assert_eq!(marker["count"],1);
        assert_eq!(marker["mailMarkers"][0]["caseKey"],"request_no_response:sales_request:1");
        assert_eq!(marker["mailMarkers"][0]["mailId"],req_case["primaryMessage"]["header"]["local_id"]);
        assert_eq!(marker["mailMarkers"][0]["count"],1);
        let wrong_manager=ControlFilter{manager_ids:Some(vec![100]),..request_marker_filter.clone()};
        assert_eq!(filter_snapshot(&snapshot,&wrong_manager).unwrap()["mailMarkers"],json!([]));

        let amb_key = "request_no_response:sales_request:2";
        let amb = find(amb_key).expect("ambiguous request");
        assert_eq!(amb["organizationLinkStatus"], "ambiguous");
        assert!(amb["organizationId"].is_null());
        let candidates: Vec<i64> = amb["organizationCandidates"].as_array().unwrap().iter().map(|c| c["organizationId"].as_i64().unwrap()).collect();
        assert_eq!(candidates, vec![2, 3]);

        let offer = find("open_discussion:offer:sales_request:3").expect("offer without response");
        assert_eq!(offer["reasonCode"], "no_incoming_after_outgoing_document");
        assert_eq!(offer["organizationId"], 2);

        // Manual confirmation applies only to control; candidates change to confirmed_manual and manager resolves.
        set_link_decision(&db, amb_key, 2, "confirmed", Some("Подтверждено вручную"), now).unwrap();
        let after_link = list_cases(&db, &ControlFilter::default(), now).unwrap();
        let amb2 = after_link["cases"].as_array().unwrap().iter().find(|c| c["caseKey"] == amb_key).unwrap().clone();
        assert_eq!(amb2["organizationId"], 2);
        assert_eq!(amb2["organizationLinkStatus"], "confirmed_manual");
        assert_eq!(amb2["organizationLinkConfirmed"], true);
        assert_eq!(amb2["managerName"], "Иван Менеджер");
        assert!(set_link_decision(&db, amb_key, 1, "confirmed", None, now).is_err(), "non-candidate cannot be linked");

        // Done persists while no new significant event exists.
        update_case(&db, "request_no_response:sales_request:1", "done", None, Some("Проверено"), now).unwrap();
        let done_filter = ControlFilter { status: Some("done".into()), ..Default::default() };
        let done = list_cases(&db, &done_filter, now).unwrap();
        assert!(done["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == "request_no_response:sales_request:1" && c["status"] == "done"));
        let active_after_done = list_cases(&db, &ControlFilter::default(), now).unwrap();
        assert!(!active_after_done["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == "request_no_response:sales_request:1"));
        let closed_marker=list_cases(&db,&request_marker_filter,now).unwrap();
        assert_eq!(closed_marker["count"],0);
        assert_eq!(closed_marker["mailMarkers"],json!([]));
        // New incoming message in the same thread is a significant event -> closed question reopens.
        seed_msg(&db, &account, 11, "m-req1-follow", "client@b.example.test", at("2026-02-21", 10), "Re: Заявка 1", "<req1follow@example.test>", "<req1@example.test>", "<req1@example.test>", "INBOX", &["req1@example.test"], "Повторно уточняем заявку");
        let now2 = at("2026-02-22", 12);
        let reopened = list_cases(&db, &ControlFilter::default(), now2).unwrap();
        let re = reopened["cases"].as_array().unwrap().iter().find(|c| c["caseKey"] == "request_no_response:sales_request:1").unwrap().clone();
        assert_eq!(re["status"], "reopened");
        assert_eq!(re["reopened"], true);
        assert_eq!(re["statusReason"], "new_significant_events_after_done");
        // Snooze persists, then a new event reopens early.
        update_case(&db, "request_no_response:sales_request:1", "snooze", Some(now2 + 7 * 86_400), None, now2).unwrap();
        let snoozed_filter = ControlFilter { status: Some("snoozed".into()), ..Default::default() };
        assert!(list_cases(&db, &snoozed_filter, now2).unwrap()["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == "request_no_response:sales_request:1" && c["status"] == "snoozed"));
        assert!(!list_cases(&db, &ControlFilter::default(), now2).unwrap()["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == "request_no_response:sales_request:1"));
        seed_msg(&db, &account, 12, "m-req1-follow2", "client@b.example.test", at("2026-02-23", 10), "Re: Заявка 1", "<req1follow2@example.test>", "<req1@example.test>", "<req1@example.test>", "INBOX", &["req1@example.test"], "Ещё одно уточнение");
        let now3 = at("2026-02-24", 12);
        let early = list_cases(&db, &ControlFilter::default(), now3).unwrap();
        let early_case = early["cases"].as_array().unwrap().iter().find(|c| c["caseKey"] == "request_no_response:sales_request:1").unwrap().clone();
        assert_eq!(early_case["status"], "reopened");
        assert_eq!(early_case["statusReason"], "new_significant_events_while_snoozed");
        update_case(&db, "request_no_response:sales_request:1", "restart", None, None, now3).unwrap();
        let restarted = list_cases(&db, &ControlFilter::default(), now3).unwrap();
        assert!(restarted["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == "request_no_response:sales_request:1" && c["status"] == "active"));

        // Filters and sorting.
        let invoices_filter = ControlFilter { tab: Some("invoices".into()), currency: Some("RUB".into()), ..Default::default() };
        let invoice_only = list_cases(&db, &invoices_filter, now3).unwrap();
        assert_eq!(invoice_only["cases"].as_array().unwrap().len(), 1);
        assert_eq!(invoice_only["cases"][0]["caseKey"], "invoice_reaction:invoice:1:101");
        let req_only = list_cases(&db, &ControlFilter { tab: Some("requests".into()), ..Default::default() }, now3).unwrap();
        assert_eq!(req_only["cases"].as_array().unwrap().len(), 2);
        let dated = list_cases(&db, &ControlFilter { date_from: Some("2026-02-07".into()), date_to: Some("2026-02-07".into()), ..Default::default() }, now3).unwrap();
        assert!(dated["cases"].as_array().unwrap().iter().all(|c| c["baseDate"] == "2026-02-07"));
        assert!(dated["cases"].as_array().unwrap().iter().any(|c| c["caseKey"] == "open_discussion:offer:sales_request:3"));
        assert!(list_cases(&db, &ControlFilter { date_from: Some("bad".into()), ..Default::default() }, now3).is_err());
        let sorted = list_cases(&db, &ControlFilter { sort: Some("waiting".into()), ..Default::default() }, now3).unwrap();
        let days: Vec<i64> = sorted["cases"].as_array().unwrap().iter().map(|c| c["daysWaiting"].as_i64().unwrap()).collect();
        assert!(days.windows(2).all(|w| w[0] >= w[1]));

        // AI analysis is explicit, uses only the selected case and limited messages, and does not change statuses.
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-enabled','true')", []).unwrap();
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-provider','mock')", []).unwrap();
        let ai = ai_analyze_case(&db, amb_key, false, now3).unwrap();
        assert_eq!(ai["result"]["provider"], "mock");
        assert_eq!(ai["result"]["canAutoSend"], false);
        assert_eq!(ai["result"]["canAutoClose"], false);
        assert!(!ai["result"]["report"]["facts"].as_array().unwrap().is_empty());
        assert!(!ai["result"]["report"]["hypotheses"].as_array().unwrap().is_empty());
        assert!(!ai["result"]["report"]["recommendations"].as_array().unwrap().is_empty());
        assert!(ai["input"]["messages"].as_array().unwrap().len() <= 6);
        assert!(ai["input"].get("archive").is_none());
        let status_after_ai: String = db.query_row("SELECT status FROM control_cases WHERE case_key=?1", [amb_key], |r| r.get(0)).unwrap_or_else(|_| "none".into());
        assert_eq!(status_after_ai, "none", "AI never closes or changes a case");
        let outgoing: i64 = db.query_row("SELECT count(*) FROM outgoing_operations", [], |r| r.get(0)).unwrap();
        assert_eq!(outgoing, 0);
    }
}
