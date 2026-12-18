//! Duplicate detection, merge preview and transactional entity merging.
use crate::*;
use rusqlite::{params, TransactionBehavior};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn err(e: impl ToString) -> String { e.to_string() }

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DuplicateEntity {
    pub id: i64,
    pub title: String,
    pub subtitle: String,
    pub inn: Option<String>,
    pub kpp: Option<String>,
    pub ogrn: Option<String>,
    pub email: Option<String>,
    pub phones: Vec<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DuplicatePair {
    pub kind: String,
    pub score: f64,
    pub reasons: Vec<String>,
    pub left: DuplicateEntity,
    pub right: DuplicateEntity,
}

fn org_name_key(name: &str) -> String {
    let mut s = name.to_lowercase().replace('ё', "е");
    for ch in ['"', '\'', '«', '»', '„', '“', ',', '.', ';', '(', ')'] {
        s = s.replace(ch, " ");
    }
    let mut tokens: Vec<String> = s.split_whitespace().map(str::to_string).collect();
    while let Some(first) = tokens.first() {
        let is_form = matches!(first.as_str(), "ооо" | "пао" | "зао" | "оао" | "ао" | "ип" | "нпо" | "ано" | "фгуп" | "гуп" | "общество" | "акционерное" | "публичное" | "закрытое" | "открытое" | "с" | "ограниченной" | "ответственностью" | "индивидуальный" | "предприниматель");
        if is_form { tokens.remove(0); } else { break; }
    }
    tokens.join(" ")
}

fn phone_keys(values: &[String]) -> Vec<String> {
    values.iter().map(|v| crate::crm::normalize_phone(v)).filter(|v| v.len() >= 10).collect()
}

pub(crate) fn org_duplicates(db: &Connection) -> Result<Vec<DuplicatePair>, String> {
    let mut stmt = db.prepare(
        "SELECT o.id,o.inn,o.kpp,o.ogrn,coalesce(o.name,o.short_name,''),coalesce(o.short_name,''),coalesce(o.city,''),coalesce(o.region,''),o.updated_at
         FROM organizations o WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL
           AND NOT EXISTS(SELECT 1 FROM own_organizations own WHERE own.organization_id=o.id) ORDER BY o.id LIMIT 10000"
    ).map_err(err)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,r.get::<_,i64>(8)?))).map_err(err)?;
    let mut phone_map: HashMap<i64, Vec<String>> = HashMap::new();
    {
        let mut s = db.prepare("SELECT organization_id,normalized FROM crm_organization_phones ORDER BY organization_id,id").map_err(err)?;
        let mapped = s.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?))).map_err(err)?;
        for row in mapped { let (id,p) = row.map_err(err)?; phone_map.entry(id).or_default().push(p); }
    }
    let mut email_map: HashMap<i64, Vec<String>> = HashMap::new();
    {
        let mut s = db.prepare("SELECT organization_id,normalized FROM crm_organization_emails ORDER BY organization_id,id").map_err(err)?;
        let mapped = s.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?))).map_err(err)?;
        for row in mapped { let (id,e) = row.map_err(err)?; email_map.entry(id).or_default().push(e); }
    }
    let mut domain_map: HashMap<i64, Vec<String>> = HashMap::new();
    {
        let mut s = db.prepare("SELECT organization_id,domain FROM crm_organization_domains ORDER BY organization_id,id").map_err(err)?;
        let mapped = s.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?))).map_err(err)?;
        for row in mapped { let (id,d) = row.map_err(err)?; domain_map.entry(id).or_default().push(d); }
    }
    let mut entities = Vec::new();
    let mut key_map: BTreeMap<String, Vec<(usize, f64, &'static str)>> = BTreeMap::new();
    for row in rows {
        let (id,inn,kpp,ogrn,name,_short,city,region,updated) = row.map_err(err)?;
        let idx = entities.len();
        let phones = phone_map.remove(&id).unwrap_or_default();
        let emails = email_map.remove(&id).unwrap_or_default();
        let domains = domain_map.remove(&id).unwrap_or_default();
        entities.push(DuplicateEntity {
            id,
            title: if name.is_empty() { format!("ИНН {inn}") } else { name.clone() },
            subtitle: format!("ИНН {}", inn),
            inn: Some(inn.clone()),
            kpp,
            ogrn: ogrn.clone(),
            email: emails.first().cloned(),
            phones: phones.clone(),
            city: Some(city).filter(|v| !v.is_empty()),
            region: Some(region).filter(|v| !v.is_empty()),
            updated_at: updated,
        });
        let mut add = |key: String, weight: f64, reason: &'static str| {
            if !key.ends_with(':') { key_map.entry(key).or_default().push((idx, weight, reason)); }
        };
        if let Some(v) = &ogrn { if v.len() >= 13 { add(format!("ogrn:{v}"), 0.99, "Совпадает ОГРН"); } }
        let name_key = org_name_key(&name);
        if name_key.len() >= 3 { add(format!("name:{name_key}"), 0.72, "Совпадает название"); }
        for p in &phones { add(format!("phone:{p}"), 0.85, "Совпадает телефон"); }
        for e in &emails { add(format!("email:{e}"), 0.92, "Совпадает email"); }
        for d in &domains { if !crate::crm::is_public_domain(d) { add(format!("domain:{d}"), 0.88, "Совпадает домен"); } }
    }
    let mut pairs: BTreeMap<(usize,usize), (f64, BTreeSet<&'static str>)> = BTreeMap::new();
    const BUCKET_NEIGHBORS: usize = 24;
    const MAX_PAIRS: usize = 4000;
    'outer: for items in key_map.values() {
        if items.len() < 2 { continue; }
        for a in 0..items.len() {
            let upper = (a + 1 + BUCKET_NEIGHBORS).min(items.len());
            for b in a+1..upper {
                let (i,wi,ri) = items[a];
                let (j,wj,rj) = items[b];
                if i == j { continue; }
                let key = if i < j { (i,j) } else { (j,i) };
                if !pairs.contains_key(&key) && pairs.len() >= MAX_PAIRS { break 'outer; }
                let score = wi.max(wj).min(0.98);
                let entry = pairs.entry(key).or_insert((0.0, BTreeSet::new()));
                if score > entry.0 { entry.0 = score; }
                entry.1.insert(ri);
                entry.1.insert(rj);
            }
        }
    }
    let mut out: Vec<DuplicatePair> = pairs.into_iter().map(|((i,j),(score,reasons))| DuplicatePair {
        kind: "organization".into(), score, reasons: reasons.into_iter().map(str::to_string).collect(),
        left: entities[i].clone(), right: entities[j].clone(),
    }).collect();
    out.sort_by(|a,b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then(a.left.id.cmp(&b.left.id)));
    out.truncate(300);
    Ok(out)
}

pub(crate) fn contact_duplicates(db: &Connection) -> Result<Vec<DuplicatePair>, String> {
    let mut stmt = db.prepare(
        "SELECT c.id,lower(trim(c.email)),coalesce(c.name,''),coalesce(c.last_name,''),coalesce(c.first_name,''),coalesce(c.middle_name,''),coalesce(c.position,''),coalesce(c.phone,''),c.updated_at
         FROM contacts c WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL ORDER BY c.id LIMIT 20000"
    ).map_err(err)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?,r.get::<_,i64>(8)?))).map_err(err)?;
    let mut email_map: HashMap<i64, Vec<String>> = HashMap::new();
    {
        let mut s = db.prepare("SELECT contact_id,normalized FROM crm_contact_emails ORDER BY contact_id,id").map_err(err)?;
        let mapped = s.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?))).map_err(err)?;
        for row in mapped { let (id,e) = row.map_err(err)?; email_map.entry(id).or_default().push(e); }
    }
    let mut phone_map: HashMap<i64, Vec<String>> = HashMap::new();
    {
        let mut s = db.prepare("SELECT contact_id,normalized FROM crm_contact_phones ORDER BY contact_id,id").map_err(err)?;
        let mapped = s.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?))).map_err(err)?;
        for row in mapped { let (id,p) = row.map_err(err)?; phone_map.entry(id).or_default().push(p); }
    }
    let mut org_map: HashMap<i64, Vec<i64>> = HashMap::new();
    {
        let mut s = db.prepare("SELECT contact_id,organization_id FROM organization_contacts ORDER BY contact_id,organization_id").map_err(err)?;
        let mapped = s.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,i64>(1)?))).map_err(err)?;
        for row in mapped { let (id,o) = row.map_err(err)?; org_map.entry(id).or_default().push(o); }
    }
    let mut entities = Vec::new();
    let mut key_map: BTreeMap<String, Vec<(usize, f64, &'static str)>> = BTreeMap::new();
    for row in rows {
        let (id,primary,name,last,first,middle,position,phone,updated) = row.map_err(err)?;
        let idx = entities.len();
        let mut emails = vec![primary.clone()];
        emails.extend(email_map.remove(&id).unwrap_or_default());
        let mut phone_list = phone_map.remove(&id).unwrap_or_default();
        phone_list.extend(phone_keys(&[phone]));
        let orgs = org_map.remove(&id).unwrap_or_default();
        let display = if !name.trim().is_empty() { name.trim().to_string() } else { [last.as_str(),first.as_str(),middle.as_str()].into_iter().filter(|v| !v.trim().is_empty()).collect::<Vec<_>>().join(" ") };
        let title = if display.trim().is_empty() { primary.clone() } else { display.clone() };
        let subtitle = if !primary.is_empty() { primary.clone() } else { position.clone() };
        entities.push(DuplicateEntity {
            id, title, subtitle, inn: None, kpp: None, ogrn: None,
            email: if primary.is_empty() { None } else { Some(primary.clone()) },
            phones: phone_list.clone(), city: None, region: None, updated_at: updated,
        });
        let mut add = |key: String, weight: f64, reason: &'static str| {
            if !key.ends_with(':') { key_map.entry(key).or_default().push((idx, weight, reason)); }
        };
        for e in &emails { if e.contains('@') { add(format!("email:{e}"), 0.97, "Совпадает email"); } }
        for p in &phone_list { if p.len() >= 10 { add(format!("phone:{p}"), 0.9, "Совпадает телефон"); } }
        let name_key = format!("{} {} {}", last.trim().to_lowercase(), first.trim().to_lowercase(), middle.trim().to_lowercase()).trim().to_string();
        if !orgs.is_empty() && name_key.split_whitespace().count() >= 2 {
            add(format!("name:{name_key}|org:{orgs:?}"), 0.58, "Совпадает ФИО и организация");
        }
    }
    let mut pairs: BTreeMap<(usize,usize), (f64, BTreeSet<&'static str>)> = BTreeMap::new();
    const BUCKET_NEIGHBORS: usize = 24;
    const MAX_PAIRS: usize = 4000;
    'outer: for items in key_map.values() {
        if items.len() < 2 { continue; }
        for a in 0..items.len() {
            let upper = (a + 1 + BUCKET_NEIGHBORS).min(items.len());
            for b in a+1..upper {
                let (i,wi,ri) = items[a]; let (j,wj,rj) = items[b];
                if i == j { continue; }
                let key = if i < j { (i,j) } else { (j,i) };
                if !pairs.contains_key(&key) && pairs.len() >= MAX_PAIRS { break 'outer; }
                let entry = pairs.entry(key).or_insert((0.0, BTreeSet::new()));
                let score = wi.max(wj).min(0.96);
                if score > entry.0 { entry.0 = score; }
                entry.1.insert(ri); entry.1.insert(rj);
            }
        }
    }
    let mut out: Vec<DuplicatePair> = pairs.into_iter().map(|((i,j),(score,reasons))| DuplicatePair {
        kind: "contact".into(), score, reasons: reasons.into_iter().map(str::to_string).collect(),
        left: entities[i].clone(), right: entities[j].clone(),
    }).collect();
    out.sort_by(|a,b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then(a.left.id.cmp(&b.left.id)));
    out.truncate(400);
    Ok(out)
}

#[tauri::command(async)]
pub(crate) fn crm_duplicate_pairs(kind: Option<String>, app_handle: tauri::AppHandle) -> Result<Vec<DuplicatePair>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    match kind.as_deref() {
        Some("organization") => org_duplicates(&db),
        Some("contact") => contact_duplicates(&db),
        _ => {
            let mut all = org_duplicates(&db)?;
            all.extend(contact_duplicates(&db)?);
            all.sort_by(|a,b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
            Ok(all)
        }
    }
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeConflict {
    pub field: String,
    pub label: String,
    pub source_value: Option<String>,
    pub target_value: Option<String>,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergePreview {
    pub kind: String,
    pub source: serde_json::Value,
    pub target: serde_json::Value,
    pub conflicts: Vec<MergeConflict>,
    pub links: serde_json::Value,
    pub warnings: Vec<String>,
}

fn val_str(value: &serde_json::Value, key: &str) -> Option<String> {
    value.get(key).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()).map(str::to_string)
}

#[tauri::command(async)]
pub(crate) fn crm_merge_preview(kind: String, source_id: i64, target_id: i64, app_handle: tauri::AppHandle) -> Result<MergePreview, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    merge_preview(&db, &kind, source_id, target_id)
}

fn merge_preview(db: &Connection, kind: &str, source_id: i64, target_id: i64) -> Result<MergePreview, String> {
    if source_id == target_id { return Err("Выберите две разные записи".into()); }
    if kind == "organization" {
        let source = crate::crm::organization_detail(&db, source_id)?;
        let target = crate::crm::organization_detail(&db, target_id)?;
        let source_v = serde_json::to_value(&source).map_err(err)?;
        let target_v = serde_json::to_value(&target).map_err(err)?;
        let fields = [("name","Наименование"),("shortName","Краткое наименование"),("kpp","КПП"),("ogrn","ОГРН"),("legalAddress","Юридический адрес"),("actualAddress","Фактический адрес"),("region","Регион"),("city","Город"),("federalDistrict","Федеральный округ"),("website","Сайт"),("serviceRegion","Регион обслуживания"),("notes","Заметка")];
        let mut conflicts = Vec::new();
        for (field,label) in fields {
            let a = val_str(&source_v, field); let b = val_str(&target_v, field);
            if a != b && (a.is_some() || b.is_some()) {
                conflicts.push(MergeConflict { field: field.into(), label: label.into(), source_value: a, target_value: b });
            }
        }
        let mut warnings = Vec::new();
        if source.inn != target.inn { warnings.push("ИНН различаются: после объединения останется ИНН основной карточки, вторая запись сохранится в журнале.".into()); }
        let links = serde_json::json!({
            "messages": source_messages_count(&db, source_id)?,
            "contacts": source.contacts.len(),
            "notes": source.note_items.len(),
            "phones": source.phones.len(),
            "emails": source.emails.len(),
            "domains": source.domains.len(),
            "branches": source.branches.len(),
            "localLinks": db.query_row("SELECT count(*) FROM crm_local_organizations WHERE organization_id=?1", [source_id], |r| r.get::<_,i64>(0)).unwrap_or(0),
            "invoices": db.query_row("SELECT count(*) FROM invoice_revisions WHERE buyer_id=?1", [source_id], |r| r.get::<_,i64>(0)).unwrap_or(0),
        });
        Ok(MergePreview { kind: kind.to_string(), source: source_v, target: target_v, conflicts, links, warnings })
    } else if kind == "contact" {
        let source = crate::crm::contact_detail(&db, source_id)?;
        let target = crate::crm::contact_detail(&db, target_id)?;
        let source_v = serde_json::to_value(&source).map_err(err)?;
        let target_v = serde_json::to_value(&target).map_err(err)?;
        let fields = [("lastName","Фамилия"),("firstName","Имя"),("middleName","Отчество"),("name","Имя полностью"),("position","Должность"),("department","Подразделение"),("notes","Заметка")];
        let mut conflicts = Vec::new();
        for (field,label) in fields {
            let a = val_str(&source_v, field); let b = val_str(&target_v, field);
            if a != b && (a.is_some() || b.is_some()) {
                conflicts.push(MergeConflict { field: field.into(), label: label.into(), source_value: a, target_value: b });
            }
        }
        let links = serde_json::json!({
            "emails": source.emails.len(),
            "phones": source.phones.len(),
            "organizations": source.organizations.len(),
            "notes": source.note_items.len(),
            "reviewItems": db.query_row("SELECT count(*) FROM crm_review_items WHERE contact_id=?1", [source_id], |r| r.get::<_,i64>(0)).unwrap_or(0),
        });
        Ok(MergePreview { kind: kind.to_string(), source: source_v, target: target_v, conflicts, links, warnings: Vec::new() })
    } else {
        Err("Неизвестный тип записи".into())
    }
}

fn source_messages_count(db: &Connection, org_id: i64) -> Result<i64, String> {
    db.query_row("SELECT count(*) FROM organization_messages WHERE organization_id=?1", [org_id], |r| r.get(0)).map_err(err)
}

fn choice<'a>(choices: Option<&'a serde_json::Value>, field: &str) -> Option<&'a str> {
    choices.and_then(|v| v.get(field)).and_then(|v| v.as_str())
}

#[tauri::command(async)]
pub(crate) fn crm_merge_entities(kind: String, source_id: i64, target_id: i64, choices: Option<serde_json::Value>, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    merge_entities(&mut db, &kind, source_id, target_id, choices)
}

fn merge_entities(db: &mut Connection, kind: &str, source_id: i64, target_id: i64, choices: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    if source_id == target_id { return Err("Выберите две разные записи".into()); }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let result = if kind == "organization" { merge_org(&tx, source_id, target_id, choices.as_ref())? } else if kind == "contact" { merge_contact(&tx, source_id, target_id, choices.as_ref())? } else { return Err("Неизвестный тип записи".into()) };
    tx.commit().map_err(err)?;
    Ok(result)
}

fn merge_org(tx: &Connection, source: i64, target: i64, choices: Option<&serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = crate::crm::organization_detail(tx, source)?;
    let _ = crate::crm::organization_detail(tx, target)?;
    let merged: bool = tx.query_row("SELECT merged_into_id IS NOT NULL FROM organizations WHERE id=?1", [source], |r| r.get(0)).map_err(err)?;
    if merged { return Err("Запись уже объединена".into()); }
    let source_name = val_str(&serde_json::to_value(crate::crm::organization_detail(tx, source)?).map_err(err)?, "name");
    let source_short = val_str(&serde_json::to_value(crate::crm::organization_detail(tx, source)?).map_err(err)?, "shortName");
    if choice(choices, "name") == Some("source") && source_name.is_some() {
        tx.execute("UPDATE organizations SET name=?2 WHERE id=?1", params![target, source_name]).map_err(err)?;
    }
    if choice(choices, "shortName") == Some("source") && source_short.is_some() {
        tx.execute("UPDATE organizations SET short_name=?2 WHERE id=?1", params![target, source_short]).map_err(err)?;
    }
    for column in ["kpp", "ogrn", "legal_address", "actual_address", "region", "city", "federal_district", "website", "service_region", "notes"] {
        let json_field = match column {
            "kpp" => "kpp", "ogrn" => "ogrn", "legal_address" => "legalAddress", "actual_address" => "actualAddress",
            "region" => "region", "city" => "city", "federal_district" => "federalDistrict", "website" => "website",
            "service_region" => "serviceRegion", _ => "notes",
        };
        if choice(choices, json_field) == Some("source") || choice(choices, column) == Some("source") {
            let value: Option<String> = tx.query_row(&format!("SELECT {column} FROM organizations WHERE id=?1"), [source], |r| r.get(0)).map_err(err)?;
            if value.is_some() {
                let sql = format!("UPDATE organizations SET {column}=?2 WHERE id=?1");
                tx.execute(&sql, params![target, value]).map_err(err)?;
            }
        }
    }
    if choice(choices, "managerId") == Some("source") {
        let manager: Option<i64> = tx.query_row("SELECT manager_id FROM organizations WHERE id=?1", [source], |r| r.get(0)).map_err(err)?;
        tx.execute("UPDATE organizations SET manager_id=?2 WHERE id=?1", params![target, manager]).map_err(err)?;
    }
    let messages: i64 = tx.execute("INSERT OR IGNORE INTO organization_messages(organization_id,message_id) SELECT ?1,message_id FROM organization_messages WHERE organization_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM organization_messages WHERE organization_id=?1", [source]).map_err(err)?;
    let local_links: i64 = tx.execute("INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) SELECT local_id,?1,source FROM crm_local_organizations WHERE organization_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM crm_local_organizations WHERE organization_id=?1", [source]).map_err(err)?;
    let contacts: i64 = tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) SELECT ?1,contact_id FROM organization_contacts WHERE organization_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM organization_contacts WHERE organization_id=?1", [source]).map_err(err)?;
    tx.execute("DELETE FROM crm_organization_branches WHERE organization_id=?1 AND EXISTS(SELECT 1 FROM crm_organization_branches b WHERE b.organization_id=?2 AND coalesce(b.kpp,'')=coalesce(crm_organization_branches.kpp,'') AND barabachka_lower(coalesce(b.name,''))=barabachka_lower(coalesce(crm_organization_branches.name,'')))", params![source, target]).map_err(err)?;
    tx.execute("UPDATE crm_organization_branches SET organization_id=?2 WHERE organization_id=?1", params![source, target]).map_err(err)?;
    let phones: i64 = tx.execute("INSERT OR IGNORE INTO crm_organization_phones(organization_id,phone,normalized,ext,label,source) SELECT ?1,phone,normalized,ext,label,source FROM crm_organization_phones WHERE organization_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM crm_organization_phones WHERE organization_id=?1", [source]).map_err(err)?;
    let emails: i64 = tx.execute("INSERT OR IGNORE INTO crm_organization_emails(organization_id,email,normalized,source) SELECT ?1,email,normalized,source FROM crm_organization_emails WHERE organization_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM crm_organization_emails WHERE organization_id=?1", [source]).map_err(err)?;
    let domains: i64 = tx.execute("INSERT OR IGNORE INTO crm_organization_domains(organization_id,domain,source) SELECT ?1,domain,source FROM crm_organization_domains WHERE organization_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM crm_organization_domains WHERE organization_id=?1", [source]).map_err(err)?;
    let notes: i64 = tx.execute("UPDATE crm_notes SET entity_id=?2,updated_at=unixepoch() WHERE entity_type='organization' AND entity_id=?1", params![source, target]).map_err(err)? as i64;
    tx.execute("UPDATE OR IGNORE crm_review_items SET organization_id=?2 WHERE organization_id=?1", params![source, target]).map_err(err)?;
    tx.execute("UPDATE crm_review_items SET status='rejected',resolved_at=unixepoch() WHERE organization_id=?1 AND status='pending'", [source]).map_err(err)?;
    let invoices: i64 = tx.execute(
        "UPDATE invoice_revisions SET buyer_id=?2 WHERE buyer_id=?1 AND NOT EXISTS(SELECT 1 FROM invoice_revisions t WHERE t.invoice_id=invoice_revisions.invoice_id AND t.content_fingerprint=invoice_revisions.content_fingerprint AND t.buyer_id=?2)",
        params![source, target]
    ).map_err(err)? as i64;
    tx.execute("UPDATE crm_assignment_rules SET organization_id=?2 WHERE organization_id=?1", params![source, target]).map_err(err)?;
    tx.execute("INSERT OR IGNORE INTO crm_assignment_exclusions(organization_id,reason,created_at) SELECT ?1,reason,created_at FROM crm_assignment_exclusions WHERE organization_id=?2", params![target, source]).map_err(err)?;
    tx.execute("DELETE FROM crm_assignment_exclusions WHERE organization_id=?1", [source]).map_err(err)?;
    tx.execute("UPDATE OR IGNORE crm_assignment_state SET organization_id=?2 WHERE organization_id=?1", params![source, target]).map_err(err)?;
    tx.execute("DELETE FROM crm_assignment_state WHERE organization_id=?1", [source]).map_err(err)?;
    tx.execute("UPDATE OR IGNORE crm_field_sources SET entity_id=?2 WHERE entity_type='organization' AND entity_id=?1", params![source, target]).map_err(err)?;
    tx.execute("DELETE FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1", [source]).map_err(err)?;
    tx.execute("UPDATE organizations SET archived_at=unixepoch(),merged_into_id=?2,updated_at=unixepoch() WHERE id=?1", params![source, target]).map_err(err)?;
    let details = serde_json::json!({"messages":messages,"localLinks":local_links,"contacts":contacts,"phones":phones,"emails":emails,"domains":domains,"notes":notes,"invoices":invoices,"choices":choices});
    tx.execute("INSERT INTO crm_merge_log(entity_type,source_id,target_id,details_json) VALUES('organization',?1,?2,?3)", params![source, target, details.to_string()]).map_err(err)?;
    serde_json::to_value(crate::crm::organization_detail(tx, target)?).map_err(err)
}

fn merge_contact(tx: &Connection, source: i64, target: i64, choices: Option<&serde_json::Value>) -> Result<serde_json::Value, String> {
    let source_detail = crate::crm::contact_detail(tx, source)?;
    let _ = crate::crm::contact_detail(tx, target)?;
    let merged: bool = tx.query_row("SELECT merged_into_id IS NOT NULL FROM contacts WHERE id=?1", [source], |r| r.get(0)).map_err(err)?;
    if merged { return Err("Запись уже объединена".into()); }
    for column in ["name", "first_name", "last_name", "middle_name", "position", "department", "notes"] {
        let json_field = match column {
            "name" => "name", "first_name" => "firstName", "last_name" => "lastName", "middle_name" => "middleName",
            "position" => "position", "department" => "department", _ => "notes",
        };
        if choice(choices, json_field) == Some("source") || choice(choices, column) == Some("source") {
            let sql = format!("UPDATE contacts SET {column}=(SELECT {column} FROM contacts WHERE id=?2) WHERE id=?1");
            tx.execute(&sql, params![target, source]).map_err(err)?;
        }
    }
    if choice(choices, "phone") == Some("source") {
        let phone: Option<String> = tx.query_row("SELECT phone FROM contacts WHERE id=?1", [source], |r| r.get(0)).map_err(err)?;
        tx.execute("UPDATE contacts SET phone=?2,phone_normalized=?3 WHERE id=?1", params![target, phone, source_detail.phones.first().map(|p| p.normalized.clone())]).map_err(err)?;
    }
    let emails: i64 = tx.execute("INSERT OR IGNORE INTO crm_contact_emails(contact_id,email,normalized,is_primary,source) SELECT ?1,email,normalized,0,source FROM crm_contact_emails WHERE contact_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM crm_contact_emails WHERE contact_id=?1", [source]).map_err(err)?;
    let phones: i64 = tx.execute("INSERT OR IGNORE INTO crm_contact_phones(contact_id,phone,normalized,ext,label,source) SELECT ?1,phone,normalized,ext,label,source FROM crm_contact_phones WHERE contact_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM crm_contact_phones WHERE contact_id=?1", [source]).map_err(err)?;
    let orgs: i64 = tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) SELECT organization_id,?1 FROM organization_contacts WHERE contact_id=?2", params![target, source]).map_err(err)? as i64;
    tx.execute("DELETE FROM organization_contacts WHERE contact_id=?1", [source]).map_err(err)?;
    let notes: i64 = tx.execute("UPDATE crm_notes SET entity_id=?2,updated_at=unixepoch() WHERE entity_type='contact' AND entity_id=?1", params![source, target]).map_err(err)? as i64;
    tx.execute("UPDATE OR IGNORE crm_review_items SET contact_id=?2 WHERE contact_id=?1", params![source, target]).map_err(err)?;
    tx.execute("UPDATE crm_review_items SET status='rejected',resolved_at=unixepoch() WHERE contact_id=?1 AND status='pending'", [source]).map_err(err)?;
    tx.execute("UPDATE contacts SET phone=coalesce(phone,(SELECT phone FROM contacts WHERE id=?2)),phone_normalized=coalesce(phone_normalized,(SELECT phone_normalized FROM contacts WHERE id=?2)) WHERE id=?1", params![target, source]).map_err(err)?;
    tx.execute("UPDATE OR IGNORE crm_field_sources SET entity_id=?2 WHERE entity_type='contact' AND entity_id=?1", params![source, target]).map_err(err)?;
    tx.execute("DELETE FROM crm_field_sources WHERE entity_type='contact' AND entity_id=?1", [source]).map_err(err)?;
    tx.execute("UPDATE contacts SET archived_at=unixepoch(),merged_into_id=?2,updated_at=unixepoch() WHERE id=?1", params![source, target]).map_err(err)?;
    let details = serde_json::json!({"emails":emails,"phones":phones,"organizations":orgs,"notes":notes,"choices":choices});
    tx.execute("INSERT INTO crm_merge_log(entity_type,source_id,target_id,details_json) VALUES('contact',?1,?2,?3)", params![source, target, details.to_string()]).map_err(err)?;
    serde_json::to_value(crate::crm::contact_detail(tx, target)?).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crm::entities::{save_contact, ContactInput, ContactDetail};

    fn memory() -> Connection { open_cache(std::path::Path::new(":memory:")).unwrap() }

    #[test]
    fn duplicate_detection_and_contact_merge_preserve_history() {
        let mut db = memory();
        let a = save_contact(&mut db, None, ContactInput { emails: Some(vec!["A@Example.ru".into(), "alias@example.ru".into()]), first_name: Some("Иван".into()), last_name: Some("Петров".into()), phones: Some(vec!["+7 (999) 111-22-33".into()]), ..Default::default() }).unwrap();
        let b = save_contact(&mut db, None, ContactInput { emails: Some(vec!["b@example.ru".into()]), first_name: Some("И.".into()), last_name: Some("Петров".into()), phones: Some(vec!["8 999 111 22 34".into()]), ..Default::default() }).unwrap();
        db.execute("UPDATE contacts SET notes='from source' WHERE id=?1", [b.id]).unwrap();
        db.execute("INSERT INTO crm_contact_emails(contact_id,email,normalized) VALUES(?1,'alias@example.ru','alias@example.ru')", [b.id]).unwrap();
        let duplicates = contact_duplicates(&db).unwrap();
        assert!(duplicates.iter().any(|p| (p.left.id == a.id && p.right.id == b.id) || (p.left.id == b.id && p.right.id == a.id)));
        let choices = serde_json::json!({"firstName":"source","notes":"source"});
        let merged = merge_contact(&db, b.id, a.id, Some(&choices)).unwrap();
        let detail: ContactDetail = serde_json::from_value(merged).unwrap();
        assert_eq!(detail.id, a.id);
        assert_eq!(detail.first_name.as_deref(), Some("И."));
        assert!(detail.emails.iter().any(|e| e.email == "alias@example.ru"));
        assert!(detail.phones.iter().any(|p| p.normalized == "79991112234"));
        let (archived, target): (Option<i64>, Option<i64>) = db.query_row("SELECT archived_at,merged_into_id FROM contacts WHERE id=?1", [b.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert!(archived.is_some());
        assert_eq!(target, Some(a.id));
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM crm_merge_log WHERE source_id=?1 AND target_id=?2)", params![b.id, a.id], |r| r.get::<_,bool>(0)).unwrap());
    }

    #[test]
    fn organization_duplicates_match_domain_without_public_domains() {
        let db = memory();
        db.execute("INSERT INTO organizations(inn,name,created_at,updated_at) VALUES('7707083893','ООО Ромашка',0,0)", []).unwrap();
        let id1 = db.last_insert_rowid();
        db.execute("INSERT INTO organizations(inn,name,created_at,updated_at) VALUES('7736050003','Ромашка',0,0)", []).unwrap();
        let id2 = db.last_insert_rowid();
        db.execute("INSERT INTO crm_organization_domains(organization_id,domain) VALUES(?1,'romashka.ru')", [id1]).unwrap();
        db.execute("INSERT INTO crm_organization_domains(organization_id,domain) VALUES(?1,'romashka.ru')", [id2]).unwrap();
        let pairs = org_duplicates(&db).unwrap();
        assert_eq!(pairs.len(), 1);
        assert!(pairs[0].reasons.iter().any(|r| r.contains("домен")));
        assert!(crate::crm::is_public_domain("gmail.com"));
        assert!(crate::crm::is_public_domain("mail.ru"));
    }
    #[test]
    fn organization_merge_moves_links_notes_and_contacts_and_is_transactional() {
        let mut db = memory();
        let source = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ромашка".into()), kpp: Some("773601001".into()),
            phones: Some(vec!["+7 (495) 111-22-33".into()]), emails: Some(vec!["sales@romashka.ru".into()]),
            domains: Some(vec!["romashka.ru".into()]), notes: Some("заметка источника".into()), ..Default::default()
        }).unwrap();
        let target = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7736050003".into(), name: Some("Ромашка".into()), kpp: Some("773601002".into()),
            phones: Some(vec!["+7 (495) 999-88-77".into()]), domains: Some(vec!["romashka.ru".into()]), ..Default::default()
        }).unwrap();
        let contact = save_contact(&mut db, None, ContactInput {
            emails: Some(vec!["client@romashka.ru".into()]), name: Some("Клиент".into()), ..Default::default()
        }).unwrap();
        db.execute("INSERT INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)", params![source.id, contact.id]).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1','a',x'01')", []).unwrap();
        db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(?1,'m1')", [source.id]).unwrap();
        let payload = serde_json::json!({"account":"a","folder":"INBOX","validity":1,"uid":1,"key":"1:1","sender":"Клиент","address":"client@romashka.ru","subject":"Test","date":"","message_id":"<m1@example.test>","unread":false,"starred":false,"folder":"INBOX","uid":1,"validity":1}).to_string();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,?1,100)", [payload]).unwrap();
        let local_id: i64 = db.query_row("SELECT id FROM local_mail WHERE account='a' AND folder='INBOX' AND validity=1 AND uid=1", [], |r| r.get(0)).unwrap();
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'extraction')", params![local_id, source.id]).unwrap();
        crate::crm::entities::add_note(&db, "organization", source.id, "Заметка").unwrap();

        let preview = merge_preview(&db, "organization", source.id, target.id).unwrap();
        assert_eq!(preview.source["id"].as_i64(), Some(source.id));
        assert_eq!(preview.target["id"].as_i64(), Some(target.id));
        assert!(preview.conflicts.iter().any(|c| c.field == "name"));
        assert_eq!(preview.links["messages"], 1);
        assert_eq!(preview.links["contacts"], 1);
        assert_eq!(preview.links["notes"], 1);
        assert!(preview.warnings.iter().any(|w| w.contains("ИНН")));

        let choices = serde_json::json!({"name":"source","notes":"source","kpp":"source"});
        let merged = merge_entities(&mut db, "organization", source.id, target.id, Some(choices)).unwrap();
        let detail: crate::crm::entities::OrganizationDetail = serde_json::from_value(merged).unwrap();
        assert_eq!(detail.id, target.id);
        assert_eq!(detail.name.as_deref(), Some("ООО Ромашка"));
        assert_eq!(detail.kpp.as_deref(), Some("773601001"));
        assert_eq!(detail.notes.as_deref(), Some("заметка источника"));
        assert!(detail.phones.iter().any(|p| p.normalized == "74951112233"));
        assert!(detail.phones.iter().any(|p| p.normalized == "74959998877"));
        assert!(detail.emails.iter().any(|e| e == "sales@romashka.ru"));
        assert!(detail.domains.iter().any(|d| d == "romashka.ru"));
        assert!(detail.contacts.iter().any(|c| c.id == contact.id));
        assert_eq!(detail.note_items.len(), 1);
        assert_eq!(detail.note_items[0].body, "Заметка");
        assert_eq!(db.query_row("SELECT count(*) FROM organization_messages WHERE organization_id=?1 AND message_id='m1'", [target.id], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM crm_local_organizations WHERE organization_id=?1 AND local_id=?2", params![target.id, local_id], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let (archived, merged_into): (Option<i64>, Option<i64>) = db.query_row("SELECT archived_at,merged_into_id FROM organizations WHERE id=?1", [source.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert!(archived.is_some());
        assert_eq!(merged_into, Some(target.id));
        assert_eq!(db.query_row("SELECT count(*) FROM crm_merge_log WHERE entity_type='organization' AND source_id=?1 AND target_id=?2", params![source.id, target.id], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert!(merge_entities(&mut db, "organization", source.id, target.id, None).is_err());
        assert!(merge_preview(&db, "organization", source.id, source.id).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

}
