//! Stage 9.3: dated counterparty checks over the existing CRM organization,
//! cached DaData payloads and explicit Zveno.ai web-search reports.
//! No parallel organization catalog is created; reports are attached to organizations.id.
use crate::commercial::{date_from_unix_utc, date_to_unix_utc};
use crate::crm::is_valid_ogrn;
use crate::inn::is_valid_inn;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const REPORT_VERSION: &str = "counterparty-report-v1";

#[derive(Clone)]
struct OrgRow {
    id: i64,
    inn: String,
    kpp: Option<String>,
    ogrn: Option<String>,
    name: Option<String>,
    short_name: Option<String>,
    website: Option<String>,
}

fn err(e: impl ToString) -> String { e.to_string() }

fn normalize_req(value: &str) -> String { value.chars().filter(|c| c.is_ascii_digit()).collect() }

fn nonempty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.chars().take(1000).collect()) }
}

fn opt_str(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => nonempty(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn number_value(value: &Value) -> Option<f64> {
    let parsed = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let cleaned: String = s.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | ',')).collect();
            cleaned.replace(',', ".").parse::<f64>().ok()
        }
        _ => None,
    }?;
    if parsed.is_finite() { Some(parsed) } else { None }
}

fn round1(value: f64) -> f64 { (value * 10.0).round() / 10.0 }

fn number_json(value: Option<f64>) -> Value {
    value.and_then(serde_json::Number::from_f64).map(Value::Number).unwrap_or(Value::Null)
}

fn normalize_date(value: &Value) -> Option<String> {
    match value {
        Value::Number(n) => {
            let raw = n.as_i64()?;
            let unix = if raw > 100_000_000_000 { raw / 1000 } else if raw > 1_000_000_000 { raw } else { return None; };
            Some(date_from_unix_utc(unix))
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.len() >= 10 && trimmed.as_bytes()[..4].iter().all(|b| b.is_ascii_digit()) {
                let candidate = &trimmed[..10];
                if date_to_unix_utc(candidate).is_some() { return Some(candidate.to_string()); }
            }
            nonempty(trimmed)
        }
        _ => None,
    }
}

fn load_org(db: &Connection, id: i64) -> Result<OrgRow, String> {
    db.query_row(
        "SELECT id,inn,kpp,ogrn,name,short_name,website FROM organizations WHERE id=?1",
        [id],
        |r| Ok(OrgRow {
            id: r.get(0)?, inn: r.get(1)?, kpp: r.get(2)?, ogrn: r.get(3)?, name: r.get(4)?,
            short_name: r.get(5)?, website: r.get(6)?,
        }),
    ).optional().map_err(err)?.ok_or_else(|| "Организация не найдена".to_string())
}

fn valid_identifiers(org: &OrgRow) -> Result<(String, Option<String>), String> {
    let inn_digits = normalize_req(&org.inn);
    let inn_ok = is_valid_inn(&inn_digits);
    let ogrn_digits = org.ogrn.as_deref().map(normalize_req).filter(|v| !v.is_empty());
    let ogrn_ok = ogrn_digits.as_deref().map(is_valid_ogrn).unwrap_or(false);
    if !inn_ok && !ogrn_ok {
        return Err("Проверка невозможна: у организации нет корректного ИНН или ОГРН".into());
    }
    if let Some(_ogrn) = ogrn_digits.as_deref() {
        if !ogrn_ok && inn_ok {
            return Err("Проверка невозможна: указанный ОГРН некорректен".into());
        }
    }
    Ok((if inn_ok { inn_digits } else { String::new() }, if ogrn_ok { ogrn_digits } else { None }))
}

fn extract_okved(data: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(items) = data.get("okveds").and_then(|v| v.as_array()) {
        for item in items {
            let code = item.get("code").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if !code.is_empty() && seen.insert(code.clone()) {
                out.push(json!({"code": code, "name": if name.is_empty() { Value::Null } else { json!(name) }, "main": item.get("main").and_then(|v| v.as_bool())}));
            }
        }
    }
    if out.is_empty() {
        if let Some(code) = data.get("okved").and_then(|v| v.as_str()).filter(|v| !v.trim().is_empty()) {
            let name = if data.get("okved_type").and_then(|v| v.as_str()) == Some("1") { "основной вид деятельности" } else { "" };
            out.push(json!({"code": code.trim(), "name": if name.is_empty() { Value::Null } else { json!(name) }, "main": true}));
        }
    }
    out.into_iter().take(20).collect()
}

fn extract_finance(data: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(arr) = data.get("finance_history").and_then(|v| v.as_array()) {
        for item in arr.iter().take(20) {
            let year = item.get("year").and_then(|v| v.as_i64()).filter(|y| (1990..=2100).contains(y));
            let revenue = item.get("revenue").and_then(number_value);
            let profit = item.get("profit").and_then(number_value);
            let expense = item.get("expense").and_then(number_value);
            let assets = item.get("assets").and_then(number_value);
            let employees = item.get("employees").or_else(|| item.get("employee_count")).and_then(number_value);
            if revenue.is_none() && profit.is_none() && expense.is_none() && assets.is_none() && employees.is_none() { continue; }
            out.push(json!({"year": year, "revenue": number_json(revenue), "profit": number_json(profit), "expense": number_json(expense), "assets": number_json(assets), "employees": number_json(employees), "currency": "RUB", "origin": "dadata", "sourceIds": ["s-dadata"]}));
        }
    }
    if let Some(fin) = data.get("finance").filter(|v| v.is_object()) {
        let year = fin.get("year").and_then(|v| v.as_i64()).filter(|y| (1990..=2100).contains(y));
        let revenue = fin.get("revenue").and_then(number_value);
        let profit = fin.get("profit").and_then(number_value);
        let expense = fin.get("expense").and_then(number_value);
        let assets = fin.get("assets").and_then(number_value);
        let employees = fin.get("employees").or_else(|| fin.get("employee_count")).and_then(number_value);
        if !out.iter().any(|item| item.get("year").and_then(|v| v.as_i64()) == year) && (revenue.is_some() || profit.is_some() || expense.is_some() || assets.is_some()) {
            out.push(json!({"year": year, "revenue": number_json(revenue), "profit": number_json(profit), "expense": number_json(expense), "assets": number_json(assets), "employees": number_json(employees), "currency": "RUB", "origin": "dadata", "sourceIds": ["s-dadata"]}));
        }
    }
    out
}

fn extract_dadata_party(data: &Value, org: &OrgRow, inn_valid: &str, ogrn_valid: Option<&str>) -> Option<Value> {
    let data_inn = data.get("inn").and_then(|v| v.as_str()).map(normalize_req).unwrap_or_default();
    let data_ogrn = data.get("ogrn").and_then(|v| v.as_str()).map(normalize_req).filter(|v| !v.is_empty());
    let inn_matches = !inn_valid.is_empty() && data_inn == inn_valid;
    let ogrn_matches = ogrn_valid.map(|o| data_ogrn.as_deref() == Some(o)).unwrap_or(false);
    if !inn_matches && !ogrn_matches { return None; }
    if let Some(expected) = ogrn_valid {
        if let Some(actual) = data_ogrn.as_deref() {
            if actual != expected { return None; }
        }
    }
    if !inn_valid.is_empty() && !data_inn.is_empty() && data_inn != inn_valid { return None; }
    let state = data.get("state").cloned().unwrap_or_else(|| json!({}));
    let management = data.get("management").cloned().unwrap_or_else(|| json!({}));
    let name = data.get("name").cloned().unwrap_or_else(|| json!({}));
    let address = data.get("address").cloned().unwrap_or_else(|| json!({}));
    Some(json!({
        "name": opt_str(data.get("name").unwrap_or(&Value::Null)).or_else(|| name.get("full_with_opf").and_then(opt_str)).or_else(|| name.get("short_with_opf").and_then(opt_str)).or_else(|| org.name.clone()),
        "shortName": name.get("short_with_opf").and_then(opt_str).or_else(|| org.short_name.clone()),
        "inn": if data_inn.is_empty() { Value::Null } else { json!(data_inn) },
        "ogrn": data_ogrn.map(|v| json!(v)).unwrap_or(Value::Null),
        "kpp": data.get("kpp").and_then(opt_str),
        "status": state.get("status").and_then(opt_str),
        "registrationDate": state.get("registration_date").and_then(normalize_date),
        "actualityDate": state.get("actuality_date").and_then(normalize_date),
        "liquidationDate": state.get("liquidation_date").and_then(normalize_date),
        "director": management.get("name").and_then(opt_str),
        "directorPost": management.get("post").and_then(opt_str),
        "okved": extract_okved(data),
        "employees": data.get("employee_count").and_then(number_value).map(|v| number_json(Some(v))).unwrap_or(Value::Null),
        "website": data.get("website").and_then(opt_str),
        "address": address.get("value").and_then(opt_str).or_else(|| address.get("unrestricted_value").and_then(opt_str)),
        "finance": extract_finance(data),
    }))
}

fn load_dadata(db: &Connection, org: &OrgRow, inn_valid: &str, ogrn_valid: Option<&str>, now: i64) -> Result<(Option<Value>, Option<Value>, Vec<String>), String> {
    let needle = if !inn_valid.is_empty() { inn_valid } else { ogrn_valid.unwrap_or("") };
    if needle.is_empty() { return Ok((None, None, Vec::new())); }
    let mut stmt = db.prepare(
        "SELECT payload_json,fetched_at,expires_at FROM crm_dadata_cache WHERE payload_json LIKE '%'||?1||'%' ORDER BY fetched_at DESC LIMIT 30",
    ).map_err(err)?;
    let rows = stmt.query_map([needle], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).map_err(err)?;
    let mut limitations = Vec::new();
    for row in rows {
        let (payload, fetched_at, expires_at) = row.map_err(err)?;
        let Ok(parsed) = serde_json::from_str::<Value>(&payload) else { continue; };
        let Some(items) = parsed.get("suggestions").and_then(|v| v.as_array()) else { continue; };
        for item in items {
            let data = item.get("data").unwrap_or(item);
            if let Some(party) = extract_dadata_party(data, org, inn_valid, ogrn_valid) {
                let stale = expires_at <= now;
                if stale { limitations.push("Сохранённые данные DaData устарели; показаны с отметкой давности.".to_string()); }
                let source = json!({
                    "id": "s-dadata", "kind": "dadata_cache", "title": "DaData (сохранённый кэш)",
                    "url": "https://dadata.ru/", "fetchedAt": fetched_at, "expiresAt": expires_at,
                    "stale": stale, "citationConfirmed": true,
                    "excerpt": "Точное совпадение по ИНН/ОГРН; внешний запрос не выполнялся.",
                });
                return Ok((Some(party), Some(source), limitations));
            }
        }
    }
    Ok((None, None, limitations))
}

fn public_identifiers(org: &OrgRow, inn_valid: &str, ogrn_valid: Option<&str>) -> Value {
    let website = org.website.as_deref().map(str::trim).filter(|v| {
        let lower = v.to_lowercase();
        (lower.starts_with("https://") || lower.starts_with("http://")) && !v.chars().any(|c| c.is_control() || c.is_whitespace())
    });
    json!({
        "inn": if inn_valid.is_empty() { Value::Null } else { json!(inn_valid) },
        "ogrn": ogrn_valid,
        "kpp": org.kpp.as_deref().map(normalize_req).filter(|v| v.len() == 9),
        "name": org.name.clone().or_else(|| org.short_name.clone()),
        "website": website,
    })
}

fn severity_value(raw: Option<&str>) -> &'static str {
    match raw.unwrap_or("unknown").to_lowercase().as_str() {
        "high" | "критический" | "высокий" => "high",
        "medium" | "средний" => "medium",
        "low" | "низкий" => "low",
        _ => "unknown",
    }
}

fn safe_external_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2000 || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) { return None; }
    let lower = trimmed.to_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) { return None; }
    let rest = trimmed.split_once("://").map(|(_, r)| r).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') { return None; }
    Some(trimmed.to_string())
}

#[derive(Default)]
struct WebFacts {
    legal: Value,
    finance: Vec<Value>,
    courts: Vec<Value>,
    bankruptcy: Vec<Value>,
    unreliable: Vec<Value>,
    risks: Vec<Value>,
    commercial: Value,
    sources: Vec<Value>,
    limitations: Vec<String>,
    used: bool,
}

fn allowed_source_ids(item: &Value, allowed: &BTreeMap<String, String>, default_ids: &[String]) -> Vec<String> {
    let mut out = BTreeSet::new();
    let urls: Vec<String> = match item.get("sourceUrls") {
        Some(Value::Array(arr)) => arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    };
    if urls.is_empty() {
        out.extend(default_ids.iter().cloned());
    } else {
        for url in urls {
            if let Some(id) = safe_external_url(&url).and_then(|u| allowed.get(&u).cloned()) { out.insert(id); }
        }
    }
    out.into_iter().collect()
}

fn web_items(value: Option<&Value>, allowed: &BTreeMap<String, String>, default_ids: &[String], dropped: &mut usize) -> Vec<Value> {
    let Some(arr) = value.and_then(|v| v.as_array()) else { return Vec::new(); };
    let mut out = Vec::new();
    for item in arr.iter().take(20) {
        let ids = allowed_source_ids(item, allowed, &[]);
        if ids.is_empty() { *dropped += 1; continue; }
        let date = item.get("date").and_then(normalize_date);
        let amount = item.get("amount").and_then(number_value);
        let severity = severity_value(item.get("severity").and_then(|v| v.as_str()));
        let title = item.get("title").and_then(opt_str).unwrap_or_default();
        let description = item.get("description").and_then(opt_str).unwrap_or_default();
        if title.is_empty() && description.is_empty() { *dropped += 1; continue; }
        out.push(json!({
            "code": item.get("code").and_then(opt_str),
            "title": if title.is_empty() { Value::Null } else { json!(title) },
            "description": if description.is_empty() { Value::Null } else { json!(description) },
            "date": date, "amount": number_json(amount), "currency": item.get("currency").and_then(opt_str).unwrap_or_else(|| "RUB".into()),
            "severity": severity, "confirmed": false, "verification": "public_source_claim", "sourceIds": ids,
        }));
    }
    let _ = default_ids;
    out
}

fn parse_web_result(outcome: &Value, org: &OrgRow, inn_valid: &str, ogrn_valid: Option<&str>, now: i64) -> WebFacts {
    let mut facts = WebFacts::default();
    let content = outcome.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let Some(report) = crate::ai::parse_json_content(content) else {
        facts.limitations.push("AI вернул некорректный JSON веб-проверки; внешние сведения не использованы.".into());
        return facts;
    };
    // Identity must match the exact organization INN/OGRN before accepting web facts.
    let identity = report.get("identity").cloned().unwrap_or_else(|| json!({}));
    let web_inn = identity.get("inn").and_then(|v| v.as_str()).map(normalize_req).unwrap_or_default();
    let web_ogrn = identity.get("ogrn").and_then(|v| v.as_str()).map(normalize_req).filter(|v| !v.is_empty());
    let inn_match = inn_valid.is_empty() || web_inn == inn_valid;
    let ogrn_match = ogrn_valid.map(|o| web_ogrn.as_deref() == Some(o)).unwrap_or(true);
    let identity_present = !web_inn.is_empty() || web_ogrn.is_some();
    if !identity_present {
        facts.limitations.push("Веб-ответ не подтвердил ИНН/ОГРН организации; внешние сведения не использованы.".into());
        return facts;
    }
    if !inn_match || !ogrn_match {
        facts.limitations.push("Веб-ответ относится к другой организации (несовпадение ИНН/ОГРН); внешние сведения отклонены.".into());
        return facts;
    }
    let annotations = outcome.get("annotations").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut allowed: BTreeMap<String, String> = BTreeMap::new();
    for (index, ann) in annotations.iter().take(10).enumerate() {
        let Some(url) = ann.get("url").and_then(|v| v.as_str()).and_then(safe_external_url) else { continue; };
        if allowed.contains_key(&url) { continue; }
        let id = format!("s-web-{}", index + 1);
        allowed.insert(url.clone(), id.clone());
        let title = ann.get("title").and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
            .unwrap_or_else(|| url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("Источник").to_string());
        let excerpt = ann.get("excerpt").and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(|v| v.chars().take(600).collect::<String>());
        facts.sources.push(json!({
            "id": id, "kind": "web_search", "title": title.chars().take(300).collect::<String>(), "url": url,
            "fetchedAt": now, "expiresAt": now, "stale": false, "citationConfirmed": true, "excerpt": excerpt,
        }));
    }
    let default_ids: Vec<String> = allowed.values().cloned().collect();
    if allowed.is_empty() {
        facts.limitations.push("Провайдер веб-поиска не вернул подтверждённые аннотации источников; внешние факты не приняты.".into());
        return facts;
    }
    facts.used = true;
    let mut dropped = 0usize;
    // Legal fields require explicit field-level sourceUrls; unrelated report links must not confirm them.
    let legal_raw = report.get("legal").cloned().unwrap_or_else(|| json!({}));
    let legal_ids = allowed_source_ids(&legal_raw, &allowed, &[]);
    if !legal_ids.is_empty() {
        let mut okved = Vec::new();
        if let Some(arr) = legal_raw.get("okved").and_then(|v| v.as_array()) {
            for item in arr.iter().take(20) {
                let code = item.get("code").and_then(opt_str).or_else(|| item.as_str().map(str::to_string)).unwrap_or_default();
                let name = item.get("name").and_then(opt_str);
                if !code.is_empty() || name.is_some() { okved.push(json!({"code": code, "name": name})); }
            }
        }
        facts.legal = json!({
            "status": legal_raw.get("status").and_then(opt_str),
            "registrationDate": legal_raw.get("registrationDate").and_then(normalize_date),
            "director": legal_raw.get("director").and_then(opt_str),
            "okved": okved,
            "employees": legal_raw.get("employees").and_then(number_value).map(|v| number_json(Some(v))).unwrap_or(Value::Null),
            "description": legal_raw.get("description").and_then(opt_str),
            "origin": "web_source_claim",
            "confirmed": false,
            "verification": "public_source_claim",
            "sourceIds": legal_ids,
        });
    }
    // Finance rows must have a matched source URL.
    if let Some(arr) = report.get("finance").and_then(|v| v.as_array()) {
        for item in arr.iter().take(20) {
            let ids = allowed_source_ids(item, &allowed, &[]);
            if ids.is_empty() { dropped += 1; continue; }
            let year = item.get("year").and_then(|v| v.as_i64()).filter(|y| (1990..=2100).contains(y));
            let revenue = item.get("revenue").and_then(number_value);
            let profit = item.get("profit").and_then(number_value);
            let expense = item.get("expense").and_then(number_value);
            let assets = item.get("assets").and_then(number_value);
            let employees = item.get("employees").and_then(number_value);
            if revenue.is_none() && profit.is_none() && expense.is_none() && assets.is_none() && employees.is_none() { continue; }
            facts.finance.push(json!({
                "year": year, "revenue": number_json(revenue), "profit": number_json(profit), "expense": number_json(expense),
                "assets": number_json(assets), "employees": number_json(employees),
                "currency": item.get("currency").and_then(opt_str).unwrap_or_else(|| "RUB".into()),
                "origin": "web", "confirmed": false, "verification": "public_source_claim", "sourceIds": ids,
            }));
        }
    }
    facts.courts = web_items(report.get("courts"), &allowed, &default_ids, &mut dropped);
    facts.bankruptcy = web_items(report.get("bankruptcy"), &allowed, &default_ids, &mut dropped);
    facts.unreliable = web_items(report.get("unreliableInfo"), &allowed, &default_ids, &mut dropped);
    facts.risks = web_items(report.get("risks"), &allowed, &default_ids, &mut dropped);
    if dropped > 0 {
        facts.limitations.push(format!("Отклонено внешних утверждений без подтверждённой ссылки на источник: {dropped}."));
    }
    // Commercial output is always hypotheses, never confirmed facts.
    let commercial = report.get("commercial").cloned().unwrap_or_else(|| json!({}));
    let collect_strings = |key: &str| -> Vec<String> {
        commercial.get(key).and_then(|v| v.as_array()).map(|arr| arr.iter().filter_map(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).take(12).map(|x| x.chars().take(500).collect()).collect()).unwrap_or_default()
    };
    let source_ids = allowed_source_ids(&commercial, &allowed, &default_ids);
    facts.commercial = json!({
        "description": commercial.get("description").and_then(opt_str),
        "equipmentNeeds": collect_strings("equipmentNeeds"),
        "cooperationDirections": collect_strings("cooperationDirections"),
        "recommendations": collect_strings("recommendations"),
        "hypotheses": collect_strings("hypotheses"),
        "sourceIds": source_ids,
    });
    if let Some(arr) = report.get("limitations").and_then(|v| v.as_array()) {
        for item in arr.iter().take(10) {
            if let Some(text) = item.as_str().map(str::trim).filter(|v| !v.is_empty()) {
                facts.limitations.push(text.chars().take(400).collect());
            }
        }
    }
    let _ = (org, now);
    facts
}

fn merge_finance(dadata: &Value, web: &[Value]) -> Vec<Value> {
    let mut by_year: BTreeMap<Option<i64>, Value> = BTreeMap::new();
    if let Some(arr) = dadata.get("finance").and_then(|v| v.as_array()) {
        for item in arr {
            let key = item.get("year").and_then(|v| v.as_i64());
            by_year.entry(key).or_insert_with(|| item.clone());
        }
    }
    for item in web {
        let key = item.get("year").and_then(|v| v.as_i64());
        if key.is_some() { by_year.insert(key, item.clone()); }
        else { by_year.insert(None, item.clone()); }
    }
    let mut out: Vec<Value> = by_year.into_values().collect();
    out.sort_by(|a, b| {
        let ya = a.get("year").and_then(|v| v.as_i64());
        let yb = b.get("year").and_then(|v| v.as_i64());
        match (ya, yb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });
    out
}

fn calculations(finance: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut prev_revenue: Option<f64> = None;
    let mut prev_profit: Option<f64> = None;
    for item in finance {
        let year = item.get("year").and_then(|v| v.as_i64());
        let revenue = item.get("revenue").and_then(number_value);
        let profit = item.get("profit").and_then(number_value);
        let revenue_growth = match (revenue, prev_revenue) {
            (Some(now), Some(prev)) if prev != 0.0 => Some(round1((now - prev) / prev.abs() * 100.0)),
            _ => None,
        };
        let profit_growth = match (profit, prev_profit) {
            (Some(now), Some(prev)) if prev != 0.0 => Some(round1((now - prev) / prev.abs() * 100.0)),
            _ => None,
        };
        let margin = match (profit, revenue) {
            (Some(p), Some(r)) if r > 0.0 => Some(round1(p / r * 100.0)),
            _ => None,
        };
        if year.is_some() || revenue.is_some() || profit.is_some() {
            out.push(json!({
                "year": year, "revenueGrowthPercent": number_json(revenue_growth),
                "profitGrowthPercent": number_json(profit_growth), "profitMarginPercent": number_json(margin),
                "calculated": true, "currency": item.get("currency").cloned().unwrap_or_else(|| json!("RUB")),
            }));
        }
        if revenue.is_some() { prev_revenue = revenue; }
        if profit.is_some() { prev_profit = profit; }
    }
    out
}

fn activity_hypotheses(okved: &[Value]) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut crane = Vec::new();
    let mut electrical = Vec::new();
    let mut cooperation = Vec::new();
    let mut saw_any = false;
    for item in okved {
        let code = item.get("code").and_then(|v| v.as_str()).unwrap_or("");
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        if code.is_empty() && name.is_empty() { continue; }
        saw_any = true;
        let crane_match = code.starts_with("28.22") || code.starts_with("28.92") || code.starts_with("49.41") || code.starts_with("38.") || ["кран", "подъ", "грузопод", "склад", "логист"].iter().any(|w| name.contains(w));
        let electrical_match = code.starts_with("27.") || code.starts_with("35.") || code.starts_with("33.14") || code.starts_with("43.21") || ["электр", "энерг", "монтаж", "слаботоч", "автоматиз"].iter().any(|w| name.contains(w));
        let wholesale_match = code.starts_with("46.6") || ["оптов", "поставк", "снабжен", "торгов"].iter().any(|w| name.contains(w));
        if crane_match {
            crane.push(json!({"group": "crane", "text": "Возможна потребность в крановом/подъёмно-транспортном оборудовании или услугах.", "basis": format!("ОКВЭД {code}{}", if name.is_empty() { String::new() } else { format!(": {name}") }), "confirmed": false}));
        }
        if electrical_match {
            electrical.push(json!({"group": "electrical", "text": "Возможна потребность в электротехническом оборудовании, монтаже или автоматизации.", "basis": format!("ОКВЭД {code}{}", if name.is_empty() { String::new() } else { format!(": {name}") }), "confirmed": false}));
        }
        if wholesale_match {
            cooperation.push(json!({"text": "Возможное направление сотрудничества: поставки/подбор оборудования через оптовую или снабженческую деятельность.", "basis": format!("ОКВЭД {code}"), "confirmed": false}));
        }
    }
    let mut needs = Vec::new();
    needs.extend(crane.into_iter().take(4));
    needs.extend(electrical.into_iter().take(4));
    if needs.is_empty() {
        needs.push(json!({"group": "unknown", "text": if saw_any { "По доступным ОКВЭД явная потребность в крановом или электротехническом оборудовании не следует; это не исключает потребность." } else { "Недостаточно данных об ОКВЭД/деятельности для оценки потребности; не делайте вывод об отсутствии потребности." }, "basis": "локальная эвристика по ОКВЭД", "confirmed": false}));
    }
    if cooperation.is_empty() {
        cooperation.push(json!({"text": "Возможные направления: уточнить у клиента задачи по оборудованию и снабжению; оценить поставки и сервис после подтверждения деятельности.", "basis": "требуется уточнение у клиента", "confirmed": false}));
    }
    (needs, cooperation, Vec::new())
}

fn build_risks(
    org: &OrgRow,
    inn_valid: &str,
    ogrn_valid: Option<&str>,
    dadata: &Option<Value>,
    web: &WebFacts,
    finance: &[Value],
    stale_dadata: bool,
    limitations: &[String],
) -> (Vec<Value>, Vec<Value>, Vec<String>) {
    let mut risks = Vec::new();
    let mut missing = Vec::new();
    let mut contradictions = Vec::new();
    let _ = org;
    if inn_valid.is_empty() { risks.push(json!({"code": "invalid_inn", "title": "Не подтверждён корректный ИНН", "description": "Проверка выполняется по ОГРН; ИНН отсутствует или некорректен.", "severity": "high", "confirmed": true, "sourceIds": []})); }
    if org.ogrn.is_some() && ogrn_valid.is_none() { risks.push(json!({"code": "invalid_ogrn", "title": "Некорректный ОГРН", "description": "Указанный ОГРН не прошёл проверку контрольной суммы/формата.", "severity": "high", "confirmed": true, "sourceIds": []})); }
    let status = dadata.as_ref().and_then(|d| d.get("status")).and_then(|v| v.as_str())
        .or_else(|| web.legal.get("status").and_then(|v| v.as_str()));
    match status {
        Some(s) if s.eq_ignore_ascii_case("ACTIVE") => {}
        Some(s) => risks.push(json!({"code": "legal_status_not_active", "title": "Организация не в статусе ACTIVE", "description": format!("Статус по доступным данным: {s}. Требуется дополнительная проверка."), "severity": if ["LIQUIDATED", "BANKRUPT"].iter().any(|x| s.eq_ignore_ascii_case(x)) { "high" } else { "medium" }, "confirmed": dadata.is_some(), "verification": if dadata.is_some() { "dadata" } else { "public_source_claim" }, "sourceIds": if dadata.is_some() { json!(["s-dadata"]) } else { web.legal.get("sourceIds").cloned().unwrap_or_else(|| json!([])) }})),
        None => missing.push("Статус организации в доступных источниках не найден.".to_string()),
    }
    if dadata.is_none() { missing.push("Сохранённые данные DaData по точному ИНН/ОГРН не найдены.".to_string()); }
    if stale_dadata { risks.push(json!({"code": "stale_dadata_cache", "title": "Данные DaData устарели", "description": "Срок актуальности сохранённого кэша DaData истёк; обновите проверку/кэш вручную.", "severity": "low", "confirmed": true, "sourceIds": ["s-dadata"]})); }
    if !web.used { missing.push("Подтверждённые данные веб-поиска (ФНС/ГИР БО/Федресурс/арбитраж/сайт) в этом отчёте отсутствуют или недоступны.".to_string()); }
    // Contradictions between DaData and web legal status.
    if let Some(d_status) = dadata.as_ref().and_then(|d| d.get("status")).and_then(|v| v.as_str()) {
        if let Some(w_status) = web.legal.get("status").and_then(|v| v.as_str()) {
            if !d_status.eq_ignore_ascii_case(w_status) {
                contradictions.push(format!("Статус DaData ({d_status}) расходится с веб-источником ({w_status})."));
            }
        }
    }
    let latest = finance.last();
    if let Some(last) = latest {
        let revenue = last.get("revenue").and_then(number_value);
        let profit = last.get("profit").and_then(number_value);
        if let Some(p) = profit {
            if p < 0.0 { risks.push(json!({"code": "negative_profit", "title": "Отрицательная прибыль по доступным данным", "description": "В последнем доступном финансовом годе прибыль отрицательная; это не вывод о неплатёжеспособности.", "severity": "medium", "confirmed": true, "sourceIds": last.get("sourceIds").cloned().unwrap_or_else(|| json!([]))})); }
        }
        if let (Some(r), Some(e)) = (revenue, last.get("expense").and_then(number_value)) {
            if r > 0.0 && e > r { risks.push(json!({"code": "expenses_exceed_revenue", "title": "Расходы превышают выручку", "description": "По доступным данным последнего года расходы выше выручки.", "severity": "medium", "confirmed": true, "sourceIds": last.get("sourceIds").cloned().unwrap_or_else(|| json!([]))})); }
        }
        if revenue.is_none() { missing.push("Выручка в последнем доступном финансовом годе отсутствует.".to_string()); }
    } else {
        missing.push("Финансовые показатели по годам не найдены в доступных источниках.".to_string());
    }
    for item in &web.courts { risks.push(json!({"code": "court_case", "title": item.get("title").and_then(|v| v.as_str()).unwrap_or("Судебный спор"), "description": item.get("description").and_then(|v| v.as_str()).unwrap_or("Есть сведения о судебном споре в публичном источнике."), "severity": item.get("severity").and_then(|v| v.as_str()).unwrap_or("unknown"), "confirmed": false, "verification": "public_source_claim", "sourceIds": item.get("sourceIds").cloned().unwrap_or_else(|| json!([])), "external": true})); }
    for item in &web.bankruptcy { risks.push(json!({"code": "bankruptcy", "title": item.get("title").and_then(|v| v.as_str()).unwrap_or("Сведения о банкротстве"), "description": item.get("description").and_then(|v| v.as_str()).unwrap_or("Есть сведения о банкротстве/процедуре в публичном источнике."), "severity": item.get("severity").and_then(|v| v.as_str()).unwrap_or("high"), "confirmed": false, "verification": "public_source_claim", "sourceIds": item.get("sourceIds").cloned().unwrap_or_else(|| json!([])), "external": true})); }
    for item in &web.unreliable { risks.push(json!({"code": "unreliable_info", "title": item.get("title").and_then(|v| v.as_str()).unwrap_or("Недостоверные сведения"), "description": item.get("description").and_then(|v| v.as_str()).unwrap_or("Есть сведения о недостоверности в публичном источнике."), "severity": item.get("severity").and_then(|v| v.as_str()).unwrap_or("high"), "confirmed": false, "verification": "public_source_claim", "sourceIds": item.get("sourceIds").cloned().unwrap_or_else(|| json!([])), "external": true})); }
    for item in &web.risks { risks.push(json!({"code": item.get("code").and_then(|v| v.as_str()).unwrap_or("web_risk"), "title": item.get("title").and_then(|v| v.as_str()).unwrap_or("Фактор риска из веб-источника"), "description": item.get("description").and_then(|v| v.as_str()).unwrap_or(""), "severity": item.get("severity").and_then(|v| v.as_str()).unwrap_or("unknown"), "confirmed": false, "verification": "public_source_claim", "sourceIds": item.get("sourceIds").cloned().unwrap_or_else(|| json!([])), "external": true})); }
    if risks.is_empty() {
        risks.push(json!({"code": "no_risk_found", "title": "Явных факторов риска в найденных сведениях не обнаружено", "description": "Отсутствие найденных сведений не означает отсутствие риска: проверьте первоисточники и актуальность данных.", "severity": "unknown", "confirmed": false, "verification": "negative_search_result", "sourceIds": []}));
    }
    let _ = limitations;
    (risks, missing.into_iter().map(|m| json!(m)).collect(), contradictions)
}

fn build_report(
    org: &OrgRow,
    inn_valid: &str,
    ogrn_valid: Option<&str>,
    dadata: Option<Value>,
    dadata_source: Option<Value>,
    dadata_limitations: Vec<String>,
    web: WebFacts,
    ai_meta: Value,
    now: i64,
    ttl_days: i64,
) -> Result<Value, String> {
    let mut limitations: Vec<String> = dadata_limitations;
    limitations.extend(web.limitations.clone());
    if let Some(arr) = ai_meta.get("limitations").and_then(|v| v.as_array()) {
        for item in arr.iter().take(5) { if let Some(s) = item.as_str() { limitations.push(s.to_string()); } }
    }
    let mut sources: Vec<Value> = Vec::new();
    if let Some(source) = dadata_source.clone() { sources.push(source); }
    sources.extend(web.sources.clone());
    let stale_dadata = sources.iter().any(|s| s.get("kind").and_then(|v| v.as_str()) == Some("dadata_cache") && s.get("stale").and_then(|v| v.as_bool()) == Some(true));
    let finance = merge_finance(dadata.as_ref().unwrap_or(&Value::Null), &web.finance);
    let calc = calculations(&finance);
    let web_legal = &web.legal;
    let d_legal = dadata.as_ref().cloned().unwrap_or_else(|| json!({}));
    let mut legal_source_ids: Vec<String> = Vec::new();
    if dadata.is_some() { legal_source_ids.push("s-dadata".into()); }
    if let Some(arr) = web_legal.get("sourceIds").and_then(|v| v.as_array()) {
        for x in arr.iter().filter_map(|v| v.as_str()) {
            if !legal_source_ids.iter().any(|i| i == x) { legal_source_ids.push(x.to_string()); }
        }
    }
    let mut web_derived_fields: Vec<String> = Vec::new();
    let mut web_missing = |name: &str, d_value: Option<&Value>, w_value: Option<&Value>| {
        let d_missing = d_value.map(|v| v.is_null() || v.as_str() == Some("")).unwrap_or(true);
        let w_present = w_value.map(|v| !v.is_null() && v.as_str() != Some("")).unwrap_or(false);
        if d_missing && w_present && !web_legal.get("sourceIds").and_then(|v| v.as_array()).map(|a| a.is_empty()).unwrap_or(true) {
            web_derived_fields.push(name.to_string());
        }
    };
    web_missing("status", d_legal.get("status"), web_legal.get("status"));
    web_missing("registrationDate", d_legal.get("registrationDate"), web_legal.get("registrationDate"));
    web_missing("director", d_legal.get("director"), web_legal.get("director"));
    web_missing("employees", d_legal.get("employees"), web_legal.get("employees"));
    web_missing("description", None, web_legal.get("description"));
    let legal_origin = if dadata.is_some() { "dadata" } else if web_legal.get("sourceIds").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false) { "web_source_claim" } else { "unknown" };
    let mut legal = json!({
        "status": d_legal.get("status").and_then(|v| v.as_str()).or_else(|| web_legal.get("status").and_then(|v| v.as_str())),
        "registrationDate": d_legal.get("registrationDate").and_then(|v| v.as_str()).or_else(|| web_legal.get("registrationDate").and_then(|v| v.as_str())),
        "director": d_legal.get("director").and_then(|v| v.as_str()).or_else(|| web_legal.get("director").and_then(|v| v.as_str())),
        "directorPost": d_legal.get("directorPost").cloned().unwrap_or(Value::Null),
        "liquidationDate": d_legal.get("liquidationDate").cloned().unwrap_or(Value::Null),
        "actualityDate": d_legal.get("actualityDate").cloned().unwrap_or(Value::Null),
        "employees": d_legal.get("employees").cloned().filter(|v| !v.is_null()).or_else(|| web_legal.get("employees").cloned().filter(|v| !v.is_null())).unwrap_or(Value::Null),
        "address": d_legal.get("address").cloned().unwrap_or(Value::Null),
        "website": d_legal.get("website").cloned().or_else(|| org.website.clone().map(Value::String)).unwrap_or(Value::Null),
        "description": web_legal.get("description").cloned().unwrap_or(Value::Null),
        "origin": legal_origin,
        "confirmed": dadata.is_some(),
        "webDerivedFields": web_derived_fields,
        "sourceIds": legal_source_ids,
    });
    let d_okved = d_legal.get("okved").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let w_okved = web_legal.get("okved").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let okved = if d_okved.is_empty() { w_okved.clone() } else if w_okved.is_empty() { d_okved.clone() } else {
        let mut combined = d_okved.clone(); for item in &w_okved { if !combined.iter().any(|x| x.get("code") == item.get("code")) { combined.push(item.clone()); } } combined
    };
    if let Some(obj) = legal.as_object_mut() { obj.insert("okved".into(), Value::Array(okved.clone())); }
    let (risks, missing, contradictions) = build_risks(org, inn_valid, ogrn_valid, &dadata, &web, &finance, stale_dadata, &limitations);
    // Confirmed commercial facts come only from DaData; web legal fields are source claims.
    let mut confirmed_facts = Vec::new();
    if dadata.is_some() {
        if let Some(status) = d_legal.get("status").and_then(|v| v.as_str()) { confirmed_facts.push(json!({"text": format!("Статус: {status}"), "sourceIds": ["s-dadata"]})); }
        if let Some(date) = d_legal.get("registrationDate").and_then(|v| v.as_str()) { confirmed_facts.push(json!({"text": format!("Дата регистрации: {date}"), "sourceIds": ["s-dadata"]})); }
        for item in d_okved.iter().take(5) {
            let code = item.get("code").and_then(|v| v.as_str()).unwrap_or("");
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if !code.is_empty() { confirmed_facts.push(json!({"text": format!("ОКВЭД {code}{}", if name.is_empty() { String::new() } else { format!(" — {name}") }), "sourceIds": ["s-dadata"]})); }
        }
    }
    let mut web_legal_claims: Vec<Value> = Vec::new();
    if let Some(ids) = web_legal.get("sourceIds").and_then(|v| v.as_array()).filter(|a| !a.is_empty()) {
        let claim = |label: &str, value: Option<&Value>| -> Option<Value> {
            let text = value.and_then(|v| if let Some(s) = v.as_str() { Some(s.to_string()) } else if !v.is_null() { Some(v.to_string()) } else { None })?;
            if text.trim().is_empty() { return None; }
            Some(json!({"text": format!("{label}: {text}"), "basis": "сведения из публичного источника (не подтверждено DaData)", "confirmed": false, "provenance": "public_source_claim", "sourceIds": ids}))
        };
        if d_legal.get("status").and_then(|v| v.as_str()).is_none() { if let Some(item) = claim("Статус (веб-источник)", web_legal.get("status")) { web_legal_claims.push(item); } }
        if d_legal.get("registrationDate").and_then(|v| v.as_str()).is_none() { if let Some(item) = claim("Дата регистрации (веб-источник)", web_legal.get("registrationDate")) { web_legal_claims.push(item); } }
        if d_legal.get("director").and_then(|v| v.as_str()).is_none() { if let Some(item) = claim("Руководитель (веб-источник)", web_legal.get("director")) { web_legal_claims.push(item); } }
        for item in w_okved.iter().take(5) {
            let code = item.get("code").and_then(|v| v.as_str()).unwrap_or("");
            if code.is_empty() || d_okved.iter().any(|x| x.get("code").and_then(|v| v.as_str()) == Some(code)) { continue; }
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            web_legal_claims.push(json!({"text": format!("ОКВЭД {code}{} (веб-источник)", if name.is_empty() { String::new() } else { format!(" — {name}") }), "basis": "сведения из публичного источника (не подтверждено DaData)", "confirmed": false, "provenance": "public_source_claim", "sourceIds": ids}));
        }
    }
    let (mut equipment_needs, mut cooperation, _) = activity_hypotheses(&okved);
    if let Some(arr) = web.commercial.get("equipmentNeeds").and_then(|v| v.as_array()) {
        for text in arr.iter().filter_map(|v| v.as_str()).take(6) {
            if !text.trim().is_empty() { equipment_needs.push(json!({"group": "web_hypothesis", "text": text.chars().take(500).collect::<String>(), "basis": "ведение веб-поиска (требует проверки)", "confirmed": false, "sourceIds": web.commercial.get("sourceIds").cloned().unwrap_or_else(|| json!([]))})); }
        }
    }
    if let Some(arr) = web.commercial.get("cooperationDirections").and_then(|v| v.as_array()) {
        for text in arr.iter().filter_map(|v| v.as_str()).take(6) {
            if !text.trim().is_empty() { cooperation.push(json!({"text": text.chars().take(500).collect::<String>(), "basis": "гипотеза по веб-источникам", "confirmed": false, "sourceIds": web.commercial.get("sourceIds").cloned().unwrap_or_else(|| json!([]))})); }
        }
    }
    let mut hypotheses: Vec<Value> = equipment_needs.iter().chain(cooperation.iter()).map(|item| json!({"text": item.get("text").cloned().unwrap_or(Value::Null), "basis": item.get("basis").cloned().unwrap_or(Value::Null), "confirmed": false, "sourceIds": item.get("sourceIds").cloned().unwrap_or_else(|| json!([]))})).collect();
    hypotheses.extend(web_legal_claims);
    for text in web.commercial.get("hypotheses").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str()).take(8) {
        if !text.trim().is_empty() { hypotheses.push(json!({"text": text.chars().take(500).collect::<String>(), "basis": "AI-гипотеза по веб-источникам", "confirmed": false})); }
    }
    let mut recommendations: Vec<Value> = Vec::new();
    if risks.iter().any(|r| r.get("severity").and_then(|v| v.as_str()) == Some("high")) {
        recommendations.push(json!("Проверить выявленные факторы высокого риска по первоисточникам до принятия коммерческих обязательств."));
    }
    if !web.used { recommendations.push(json!("Веб-поиск не дал подтверждённых данных или недоступен: проверьте ФНС/ЕГИРЮЛ, ГИР БО, Федресурс и арбитраж вручную либо обновите проверку при доступе.")); }
    recommendations.push(json!("Уточнить у клиента актуальные задачи по крановому/электротехническому оборудованию; не делать вывод о парке оборудования или потребностях без подтверждения."));
    recommendations.push(json!("Запросить у менеджера/клиента подтверждение реквизитов и ответственного лица перед сделкой; не считать отсутствие найденных сведений отсутствием риска."));
    for text in web.commercial.get("recommendations").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str()).take(6) {
        if !text.trim().is_empty() { recommendations.push(json!(text.chars().take(500).collect::<String>())); }
    }
    let commercial_description = web.commercial.get("description").and_then(|v| v.as_str()).map(str::to_string).or_else(|| {
        let first = okved.first().and_then(|v| v.get("name")).and_then(|v| v.as_str()).filter(|v| !v.is_empty());
        first.map(|n| format!("Основной вид деятельности по ОКВЭД: {n}."))
    });
    let status = if web.used || dadata.is_some() { if web.used && dadata.is_some() { "complete" } else { "partial" } } else { "local_only" };
    let expires_at = now + ttl_days * 86_400;
    let fingerprint = crate::ocr::sha256_hex(format!("{REPORT_VERSION}|{}|{}|{}|{}|{}", org.id, inn_valid, ogrn_valid.unwrap_or(""), now, sources.len()).as_bytes());
    if limitations.is_empty() && !web.used { limitations.push("Внешний веб-поиск не выполнялся; отчёт основан на локальных данных и сохранённом кэше DaData.".into()); }
    limitations.sort(); limitations.dedup();
    let sources_json = Value::Array(sources.clone());
    let facts_json = json!({
        "legal": legal, "finance": finance, "calculations": calc, "courts": web.courts,
        "bankruptcy": web.bankruptcy, "unreliableInfo": web.unreliable, "risks": risks,
        "contradictions": contradictions, "missing": missing,
    });
    let commercial_json = json!({
        "confirmedFacts": confirmed_facts,
        "description": commercial_description,
        "hypotheses": hypotheses,
        "equipmentNeeds": equipment_needs,
        "cooperationDirections": cooperation,
        "recommendations": recommendations,
    });
    let report = json!({
        "reportVersion": REPORT_VERSION,
        "organization": {
            "id": org.id, "inn": org.inn, "kpp": org.kpp, "ogrn": org.ogrn,
            "name": org.name, "shortName": org.short_name, "website": org.website,
        },
        "checkedAt": now, "expiresAt": expires_at, "ttlDays": ttl_days,
        "cacheStatus": "fresh", "status": status, "fingerprint": fingerprint,
        "isRevenue": false,
        "facts": facts_json,
        "sources": sources_json,
        "commercial": commercial_json,
        "ai": ai_meta,
        "limitations": limitations,
        "disclaimer": "Отсутствие найденных сведений не означает отсутствие риска; коммерческие выводы — гипотезы; отчёт не гарантирует платёжеспособность и не является юридическим заключением.",
    });
    Ok(report)
}

fn history_rows(db: &Connection, organization_id: i64) -> Result<Vec<Value>, String> {
    let mut stmt = db.prepare(
        "SELECT id,checked_at,expires_at,status,ai_provider,ai_model,web_search_used FROM counterparty_reports WHERE organization_id=?1 ORDER BY checked_at DESC,id DESC LIMIT 20",
    ).map_err(err)?;
    let rows = stmt.query_map([organization_id], |r| Ok(json!({
        "reportId": r.get::<_, i64>(0)?, "checkedAt": r.get::<_, i64>(1)?, "expiresAt": r.get::<_, i64>(2)?,
        "status": r.get::<_, String>(3)?, "provider": r.get::<_, Option<String>>(4)?,
        "model": r.get::<_, Option<String>>(5)?, "webSearchUsed": r.get::<_, i64>(6)? == 1,
    }))).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

pub(super) fn get_report_with(db: &Connection, organization_id: i64, report_id: Option<i64>, now: i64) -> Result<Value, String> {
    let _ = load_org(db, organization_id)?;
    let row: Option<(i64, i64, i64, String)> = if let Some(id) = report_id {
        db.query_row("SELECT id,checked_at,expires_at,report_json FROM counterparty_reports WHERE id=?1 AND organization_id=?2", params![id, organization_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional().map_err(err)?
    } else {
        db.query_row("SELECT id,checked_at,expires_at,report_json FROM counterparty_reports WHERE organization_id=?1 ORDER BY checked_at DESC,id DESC LIMIT 1", [organization_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional().map_err(err)?
    };
    let history = history_rows(db, organization_id)?;
    let Some((id, checked_at, expires_at, raw)) = row else {
        return Ok(json!({"report": Value::Null, "history": history}));
    };
    let mut report: Value = serde_json::from_str(&raw).map_err(err)?;
    let fresh = expires_at > now;
    if let Some(obj) = report.as_object_mut() {
        obj.insert("reportId".into(), json!(id));
        obj.insert("checkedAt".into(), json!(checked_at));
        obj.insert("expiresAt".into(), json!(expires_at));
        obj.insert("cacheStatus".into(), json!(if fresh { "fresh" } else { "stale" }));
    }
    Ok(json!({"report": report, "history": history}))
}

pub(super) fn check_with_transport(
    db: &Connection,
    organization_id: i64,
    force: bool,
    now: i64,
    transport: &dyn crate::ai::AiTransport,
    token_override: Option<&str>,
) -> Result<Value, String> {
    let org = load_org(db, organization_id)?;
    let (inn_valid, ogrn_valid) = valid_identifiers(&org)?;
    let ttl_days = db.query_row("SELECT payload FROM settings WHERE key='counterparty-report-ttl-days'", [], |r| r.get::<_, String>(0)).optional().ok().flatten()
        .and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(30).clamp(1, 365);
    if !force {
        let latest: Option<(i64, i64)> = db.query_row(
            "SELECT id,expires_at FROM counterparty_reports WHERE organization_id=?1 AND inn=?2 ORDER BY checked_at DESC,id DESC LIMIT 1",
            params![organization_id, org.inn], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(err)?;
        if let Some((id, expires_at)) = latest {
            if expires_at > now {
                let mut result = get_report_with(db, organization_id, Some(id), now)?;
                if let Some(obj) = result.as_object_mut() { obj.insert("cachedReport".into(), json!(true)); }
                return Ok(result);
            }
        }
    }
    let (dadata, dadata_source, dadata_limitations) = load_dadata(db, &org, &inn_valid, ogrn_valid.as_deref(), now)?;
    let identifiers = public_identifiers(&org, &inn_valid, ogrn_valid.as_deref());
    let mut ai_meta = json!({
        "used": false, "provider": null, "model": null, "cached": false, "paidModelUsed": false,
        "usage": {"promptTokens":0,"completionTokens":0,"totalTokens":0},
        "webSearchUsed": false, "webSearchCost": null, "limitations": [],
    });
    let mut web = WebFacts::default();
    match crate::ai::counterparty_web_search_with_transport(db, transport, token_override, &identifiers, force) {
        Ok(outcome) => {
            let parsed_content = outcome.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let parsed = crate::ai::parse_json_content(parsed_content);
            let identity_ok = parsed.as_ref().and_then(|r| r.get("identity")).is_some();
            if identity_ok {
                web = parse_web_result(&outcome, &org, &inn_valid, ogrn_valid.as_deref(), now);
            } else {
                web.limitations.push("Веб-ответ не содержит подтверждения личности организации; сведения отклонены.".into());
            }
            ai_meta = json!({
                "used": true,
                "provider": outcome.get("provider").cloned().unwrap_or(Value::Null),
                "model": outcome.get("model").cloned().unwrap_or(Value::Null),
                "cached": outcome.get("cached").and_then(|v| v.as_bool()).unwrap_or(false),
                "paidModelUsed": outcome.get("paidModelUsed").and_then(|v| v.as_bool()).unwrap_or(false),
                "usage": outcome.get("usage").cloned().unwrap_or_else(|| json!({})),
                "webSearchUsed": web.used,
                "webSearchCost": outcome.pointer("/webSearch/cost").cloned().unwrap_or(Value::Null),
                "limitations": web.limitations.clone(),
                "promptVersion": outcome.get("promptVersion").cloned().unwrap_or(Value::Null),
            });
        }
        Err(message) => {
            let limitation = if message.contains("не разрешён") || message.contains("недоступен") || message.contains("отключены") || message.contains("не разрешена") {
                format!("Веб-поиск не выполнялся: {message}")
            } else {
                format!("Веб-поиск недоступен или завершился ошибкой; локальный анализ сохранён: {message}")
            };
            ai_meta["limitations"] = json!([limitation.clone()]);
            web.limitations.push(limitation);
        }
    }
    let report = build_report(&org, &inn_valid, ogrn_valid.as_deref(), dadata, dadata_source, dadata_limitations, web, ai_meta, now, ttl_days)?;
    let status = report.get("status").and_then(|v| v.as_str()).unwrap_or("partial").to_string();
    let facts_json = report.get("facts").cloned().unwrap_or_else(|| json!({})).to_string();
    let sources_json = report.get("sources").cloned().unwrap_or_else(|| json!([])).to_string();
    let analysis_json = report.get("commercial").cloned().unwrap_or_else(|| json!({})).to_string();
    let ai_provider = report.pointer("/ai/provider").and_then(|v| v.as_str()).map(str::to_string);
    let ai_model = report.pointer("/ai/model").and_then(|v| v.as_str()).map(str::to_string);
    let web_used = report.pointer("/ai/webSearchUsed").and_then(|v| v.as_bool()).unwrap_or(false);
    let fingerprint = report.get("fingerprint").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let expires_at = report.get("expiresAt").and_then(|v| v.as_i64()).unwrap_or(now + ttl_days * 86_400);
    db.execute(
        "INSERT INTO counterparty_reports(organization_id,inn,ogrn,checked_at,expires_at,status,fingerprint,facts_json,sources_json,analysis_json,report_json,ai_provider,ai_model,web_search_used)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![organization_id, org.inn, ogrn_valid, now, expires_at, status, fingerprint, facts_json, sources_json, analysis_json, report.to_string(), ai_provider, ai_model, if web_used { 1 } else { 0 }],
    ).map_err(err)?;
    let id = db.last_insert_rowid();
    let mut report = report;
    if let Some(obj) = report.as_object_mut() { obj.insert("reportId".into(), json!(id)); }
    db.execute("UPDATE counterparty_reports SET report_json=?2 WHERE id=?1", params![id, report.to_string()]).map_err(err)?;
    let mut result = get_report_with(db, organization_id, Some(id), now)?;
    if let Some(obj) = result.as_object_mut() { obj.insert("cachedReport".into(), json!(false)); }
    Ok(result)
}

#[tauri::command(async)]
pub(super) fn counterparty_get_report(organization_id: i64, report_id: Option<i64>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    get_report_with(&db, organization_id, report_id, unix_now())
}

#[tauri::command(async)]
pub(super) fn counterparty_check(organization_id: i64, force: Option<bool>, app_handle: tauri::AppHandle) -> Result<Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    check_with_transport(&db, organization_id, force.unwrap_or(false), unix_now(), &crate::ai::CurlTransport, None)
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn memory() -> Connection { super::super::open_cache(std::path::Path::new(":memory:")).unwrap() }
    fn now() -> i64 { date_to_unix_utc("2026-02-20").unwrap() + 12 * 3600 }

    fn seed_org(db: &Connection, id: i64, inn: &str, ogrn: Option<&str>, name: &str) -> i64 {
        db.execute(
            "INSERT OR IGNORE INTO organizations(id,inn,name,short_name,kpp,ogrn,website,notes,manager_id,data_updated_at) VALUES(?1,?2,?3,?3,'773601001',?4,'https://example.test','секретная внутренняя заметка',NULL,unixepoch())",
            params![id, inn, name, ogrn],
        ).unwrap();
        db.execute("INSERT OR IGNORE INTO crm_contact_emails(contact_id,email,normalized,is_primary,source) SELECT 1,'secret@example.test','secret@example.test',1,'manual' WHERE EXISTS(SELECT 1 FROM contacts WHERE id=1)", []).unwrap();
        id
    }

    fn seed_contact(db: &Connection, email: &str) {
        db.execute("INSERT OR IGNORE INTO contacts(id,email,name,phone) VALUES(1,?1,'Секретный Контакт','+79990000000')", [email]).unwrap();
        db.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(1,1)", []).unwrap();
    }

    fn seed_dadata(db: &Connection, payload: Value, fetched_at: i64, expires_at: i64) {
        db.execute(
            "INSERT OR REPLACE INTO crm_dadata_cache(cache_key,endpoint,payload_json,fetched_at,expires_at) VALUES('findById/party:7707083893','findById/party',?1,?2,?3)",
            params![payload.to_string(), fetched_at, expires_at],
        ).unwrap();
    }

    fn dadata_payload() -> Value {
        json!({"suggestions":[
            {"value":"ООО Тестовый Завод","data":{"inn":"7728168971","ogrn":"1027700132195","name":{"full_with_opf":"ООО ТЕСТОВЫЙ ЗАВОД","short_with_opf":"ООО Тестовый Завод"},"state":{"status":"LIQUIDATED"},"management":{"name":"Чужой Директор"},"okved":"99.00"}},
            {"value":"ООО Тестовый Завод","data":{
                "inn":"7707083893","ogrn":"1027700132195","kpp":"773601001",
                "name":{"full_with_opf":"ОБЩЕСТВО С ОГРАНИЧЕННОЙ ОТВЕТСТВЕННОСТЬЮ ТЕСТОВЫЙ ЗАВОД","short_with_opf":"ООО Тестовый Завод"},
                "state":{"status":"ACTIVE","registration_date":"2015-03-10","actuality_date":1767225600000i64},
                "management":{"name":"Иванов Иван Иванович","post":"Генеральный директор"},
                "okved":"28.22","okveds":[{"code":"28.22","name":"Производство подъёмно-транспортного оборудования","main":true},{"code":"27.11","name":"Производство электродвигателей","main":false}],
                "finance":{"year":2024,"revenue":120000000,"profit":12000000,"expense":90000000},
                "employee_count":150,"website":"https://example.test"
            }}
        ]})
    }

    struct MockTransport { response: Result<(u16, String), String>, requests: Mutex<Vec<(String, String, Value)>> }
    impl MockTransport {
        fn ok(body: String) -> Self { Self { response: Ok((200, body)), requests: Mutex::new(Vec::new()) } }
        fn status(code: u16) -> Self { Self { response: Ok((code, "{}".into())), requests: Mutex::new(Vec::new()) } }
    }
    impl crate::ai::AiTransport for MockTransport {
        fn chat(&self, url: &str, token: &str, body: &Value) -> Result<(u16, String), String> {
            self.requests.lock().unwrap().push((url.to_string(), token.to_string(), body.clone()));
            self.response.clone()
        }
    }

    fn enable_zveno(db: &Connection, web_consent: bool) {
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-enabled','true')", []).unwrap();
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-provider','zveno')", []).unwrap();
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-data-consent','true')", []).unwrap();
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-web-search-consent',?1)", [if web_consent { "true" } else { "false" }]).unwrap();
    }

    fn allow_paid_web(db: &Connection) {
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-paid-allowed','true'),('ai-monthly-paid-requests','20')", []).unwrap();
    }

    fn web_content(identity_inn: &str) -> Value {
        json!({
            "identity": {"inn": identity_inn, "ogrn": "1027700132195", "name": "ООО Тестовый Завод"},
            "legal": {"status":"ACTIVE","registrationDate":"2015-03-10","director":"Иванов Иван Иванович","okved":[{"code":"28.22","name":"Производство подъёмно-транспортного оборудования"}],"employees":150,"description":"Производитель подъёмного оборудования.","sourceUrls":["https://egrul.nalog.ru/company/7707083893"]},
            "finance": [
                {"year":2023,"revenue":100000000,"profit":5000000,"expense":85000000,"employees":130,"currency":"RUB","sourceUrls":["https://bo.nalog.ru/company/7707083893"]},
                {"year":2024,"revenue":120000000,"profit":12000000,"expense":90000000,"assets":200000000,"employees":150,"currency":"RUB","sourceUrls":["https://bo.nalog.ru/company/7707083893"]},
                {"year":2025,"revenue":999999999,"sourceUrls":["https://evil.example/fake"]}
            ],
            "courts": [{"title":"Спор по договору поставки","description":"Судебное дело в арбитражном суде.","date":"2025-05-01","amount":250000,"currency":"RUB","severity":"medium","sourceUrls":["https://kad.arbitr.ru/Card/123"]}],
            "bankruptcy": [],
            "unreliableInfo": [],
            "risks": [{"code":"registry_note","title":"Сведения реестра","description":"Проверьте актуальность записи.","severity":"low","sourceUrls":["https://egrul.nalog.ru/company/7707083893"]}],
            "commercial": {"description":"Возможный поставщик подъёмного оборудования.","equipmentNeeds":["Возможна потребность в электротехническом оборудовании для производства."],"cooperationDirections":["Поставки кранового оборудования"],"recommendations":["Уточнить номенклатуру у клиента."],"hypotheses":["Клиент может расширять производство."]},
            "limitations": ["Не все реестры доступны без CAPTCHA."],
            "sourceUrls": ["https://egrul.nalog.ru/company/7707083893","https://bo.nalog.ru/company/7707083893","https://kad.arbitr.ru/Card/123"]
        })
    }
    fn web_http(content: &Value, annotations: Vec<Value>) -> String {
        json!({
            "choices": [{"finish_reason":"stop","message":{"content": content.to_string(),"annotations": annotations}}],
            "usage": {"prompt_tokens": 120, "completion_tokens": 80, "total_tokens": 200}
        }).to_string()
    }
    fn citations() -> Vec<Value> {
        vec![
            json!({"type":"url_citation","url_citation":{"url":"https://egrul.nalog.ru/company/7707083893","title":"ЕГРЮЛ","content":"Запись организации","start_index":0,"end_index":10}}),
            json!({"type":"url_citation","url_citation":{"url":"https://bo.nalog.ru/company/7707083893","title":"ГИР БО","content":"Бухгалтерская отчетность","start_index":10,"end_index":20}}),
            json!({"type":"url_citation","url_citation":{"url":"https://kad.arbitr.ru/Card/123","title":"Арбитраж","content":"Дело","start_index":20,"end_index":30}}),
            json!({"type":"url_citation","url_citation":{"url":"javascript:alert(1)","title":"bad","content":"bad"}}),
            json!({"type":"url_citation","url_citation":{"url":"https://user:pass@evil.example/x","title":"bad2","content":"bad2"}}),
        ]
    }

    #[test]
    fn counterparty_local_dadata_report_cache_history_and_no_mixing() {
        let db = memory();
        let now = now();
        let org = seed_org(&db, 1, "7707083893", Some("1027700132195"), "ООО Тестовый Завод");
        seed_dadata(&db, dadata_payload(), now - 10 * 86_400, now + 20 * 86_400);
        let transport = MockTransport::status(500);
        let result = check_with_transport(&db, org, false, now, &transport, None).unwrap();
        assert!(transport.requests.lock().unwrap().is_empty(), "mock/disabled provider must not call network");
        let report = &result["report"];
        assert_eq!(report["facts"]["legal"]["status"], "ACTIVE", "same-name organization with different INN must be ignored");
        assert_eq!(report["facts"]["legal"]["director"], "Иванов Иван Иванович");
        assert_eq!(report["facts"]["legal"]["okved"][0]["code"], "28.22");
        assert_eq!(report["facts"]["finance"][0]["year"], 2024);
        assert_eq!(report["facts"]["calculations"][0]["calculated"], true);
        assert!(report["facts"]["risks"].as_array().unwrap().iter().any(|r| r["code"] == "no_risk_found" && r["description"].as_str().unwrap().contains("не означает отсутствие риска")));
        assert!(report["facts"]["missing"].as_array().unwrap().iter().any(|m| m.as_str().unwrap().contains("веб-поиска")));
        assert_eq!(report["ai"]["webSearchUsed"], false);
        assert_eq!(report["status"], "partial");
        assert_eq!(report["sources"][0]["kind"], "dadata_cache");
        assert!(report["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("Веб-поиск не выполнялся") || l.as_str().unwrap().contains("mock")));
        let needs = report["commercial"]["equipmentNeeds"].as_array().unwrap();
        assert!(needs.iter().any(|n| n["group"] == "crane" && n["confirmed"] == false));
        assert!(needs.iter().any(|n| n["group"] == "electrical" && n["confirmed"] == false));
        assert_eq!(report["commercial"]["hypotheses"][0]["confirmed"], false);

        // Saved report is available offline; fresh check reuses report cache without network.
        let offline = get_report_with(&db, org, None, now + 86_400).unwrap();
        assert_eq!(offline["report"]["reportId"], report["reportId"]);
        assert_eq!(offline["report"]["cacheStatus"], "fresh");
        assert_eq!(offline["history"].as_array().unwrap().len(), 1);
        let cached = check_with_transport(&db, org, false, now + 86_400, &MockTransport::status(500), None).unwrap();
        assert_eq!(cached["cachedReport"], true);
        assert_eq!(cached["report"]["reportId"], report["reportId"]);
        // After TTL the report remains viewable offline with stale status.
        let stale_view = get_report_with(&db, org, None, now + 40 * 86_400).unwrap();
        assert_eq!(stale_view["report"]["cacheStatus"], "stale");

        // Invalid INN without valid OGRN is refused.
        let bad = seed_org(&db, 2, "7707083894", None, "ООО Некорректный");
        assert!(check_with_transport(&db, bad, false, now, &MockTransport::status(500), None).unwrap_err().contains("корректного ИНН"));
        // Missing data remains explicit: no DaData and no web consent.
        let empty = seed_org(&db, 3, "500100732259", None, "ООО Без Данных");
        let empty_result = check_with_transport(&db, empty, false, now, &MockTransport::status(500), None).unwrap();
        assert_eq!(empty_result["report"]["status"], "local_only");
        assert!(empty_result["report"]["facts"]["missing"].as_array().unwrap().iter().any(|m| m.as_str().unwrap().contains("DaData")));
        assert!(empty_result["report"]["facts"]["finance"].as_array().unwrap().is_empty());
        assert!(empty_result["report"]["facts"]["risks"][0]["description"].as_str().unwrap().contains("не означает отсутствие риска"));
        assert!(empty_result["report"]["commercial"]["equipmentNeeds"][0]["text"].as_str().unwrap().contains("Недостаточно данных"));
    }

    #[test]
    fn counterparty_web_search_uses_plugins_consent_citations_and_cost_controls() {
        let db = memory();
        let now = now();
        let org = seed_org(&db, 1, "7707083893", Some("1027700132195"), "ООО Тестовый Завод");
        seed_contact(&db, "secret@example.test");
        seed_dadata(&db, dadata_payload(), now - 86_400, now + 20 * 86_400);
        enable_zveno(&db, true);
        allow_paid_web(&db);
        let content = web_content("7707083893");
        let transport = MockTransport::ok(web_http(&content, citations()));
        let result = check_with_transport(&db, org, false, now, &transport, Some("test-token")).unwrap();
        let report = &result["report"];
        assert_eq!(report["status"], "complete");
        assert_eq!(report["ai"]["provider"], "zveno");
        assert_eq!(report["ai"]["model"], "nvidia/nemotron-3-ultra-550b-a55b:free");
        assert_eq!(report["ai"]["paidModelUsed"], false);
        assert_eq!(report["ai"]["webSearchUsed"], true);
        assert_eq!(report["ai"]["webSearchCost"]["estimatedCostRub"], 1.8);
        assert_eq!(report["ai"]["webSearchCost"]["maxResults"], 3);
        assert_eq!(report["ai"]["usage"]["totalTokens"], 200);
        assert!(report["facts"]["legal"]["description"].as_str().unwrap().contains("подъёмного"));
        assert_eq!(report["facts"]["legal"]["origin"], "dadata");
        assert_eq!(report["facts"]["legal"]["confirmed"], true);
        assert!(report["facts"]["legal"]["webDerivedFields"].as_array().unwrap().iter().any(|f| f == "description"));
        let finance = report["facts"]["finance"].as_array().unwrap();
        assert_eq!(finance.len(), 2, "unconfirmed web row must be dropped");
        assert_eq!(finance[1]["year"], 2024);
        assert_eq!(finance[1]["revenue"], 120000000.0);
        assert_eq!(finance[1]["confirmed"], false);
        assert_eq!(finance[1]["verification"], "public_source_claim");
        let calc = report["facts"]["calculations"].as_array().unwrap();
        assert_eq!(calc[1]["year"], 2024);
        assert_eq!(calc[1]["revenueGrowthPercent"], 20.0);
        assert_eq!(calc[1]["profitMarginPercent"], 10.0);
        assert!(report["facts"]["risks"].as_array().unwrap().iter().any(|r| r["code"] == "court_case" && r["sourceIds"].as_array().unwrap().iter().any(|s| s == "s-web-3") && r["confirmed"] == false && r["verification"] == "public_source_claim"));
        assert!(report["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("Отклонено внешних утверждений")));
        let urls: Vec<&str> = report["sources"].as_array().unwrap().iter().filter_map(|s| s["url"].as_str()).collect();
        assert!(urls.contains(&"https://egrul.nalog.ru/company/7707083893"));
        assert!(urls.contains(&"https://bo.nalog.ru/company/7707083893"));
        assert!(urls.iter().all(|u| !u.contains("evil.example") && !u.starts_with("javascript") && !u.contains("@")));
        assert!(report["commercial"]["hypotheses"].as_array().unwrap().iter().any(|h| h["text"].as_str().unwrap().contains("расширять производство") && h["confirmed"] == false));
        assert!(report["commercial"]["recommendations"].as_array().unwrap().iter().any(|r| r.as_str().unwrap().contains("номенклатуру")));
        // Outbound request contains only public identifiers.
        let requests = transport.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let (url, token, body) = requests[0].clone();
        assert_eq!(url, "https://api.zveno.ai/v1/chat/completions");
        assert_eq!(token, "test-token");
        assert_eq!(body["model"], "nvidia/nemotron-3-ultra-550b-a55b:free");
        assert_eq!(body["plugins"][0]["id"], "web");
        assert_eq!(body["plugins"][0]["max_results"], 3);
        assert!(body["plugins"][0]["search_prompt"].as_str().unwrap().contains("недоверенные"));
        let user = body["messages"][1]["content"].as_str().unwrap();
        assert!(user.contains("7707083893") && user.contains("1027700132195"));
        assert!(!user.contains("секретная") && !user.contains("secret@example.test") && !user.contains("Секретный Контакт"));
        assert!(!user.to_lowercase().contains("notes"));
        drop(requests);
        let usage: i64 = db.query_row("SELECT count(*) FROM ai_usage WHERE request_kind='counterparty_web_search' AND success=1", [], |r| r.get(0)).unwrap();
        assert_eq!(usage, 1);
        // Fresh saved report prevents another external request.
        let cached = check_with_transport(&db, org, false, now + 3600, &MockTransport::status(500), Some("test-token")).unwrap();
        assert_eq!(cached["cachedReport"], true);
        assert_eq!(transport.requests.lock().unwrap().len(), 1);
        // Manual refresh bypasses report cache; fresh web request is made again.
        let refreshed = check_with_transport(&db, org, true, now + 7200, &MockTransport::ok(web_http(&web_content("7707083893"), citations())), Some("test-token")).unwrap();
        assert_eq!(refreshed["cachedReport"], false);
        assert_eq!(refreshed["history"].as_array().unwrap().len(), 2);
        assert_eq!(transport.requests.lock().unwrap().len(), 1);
    }

    #[test]
    fn counterparty_identity_mismatch_citations_consent_stale_and_api_errors_keep_local_analysis() {
        let db = memory();
        let now = now();
        let org = seed_org(&db, 1, "7707083893", Some("1027700132195"), "ООО Тестовый Завод");
        seed_dadata(&db, dadata_payload(), now - 60 * 86_400, now - 86_400); // expired cache
        // Separate web consent is required even with Zveno enabled.
        enable_zveno(&db, false);
        let transport = MockTransport::ok(web_http(&web_content("7707083893"), citations()));
        let no_consent = check_with_transport(&db, org, true, now, &transport, Some("test-token")).unwrap();
        assert!(transport.requests.lock().unwrap().is_empty(), "no web consent means no external request");
        assert!(no_consent["report"]["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("не разрешён")));
        assert!(no_consent["report"]["sources"][0]["stale"] == true);
        assert!(no_consent["report"]["facts"]["risks"].as_array().unwrap().iter().any(|r| r["code"] == "stale_dadata_cache"));
        assert_eq!(no_consent["report"]["facts"]["legal"]["status"], "ACTIVE", "local DaData analysis still works offline");

        // Identity mismatch in web answer is rejected entirely; no same-name facts are mixed.
        enable_zveno(&db, true);
        allow_paid_web(&db);
        let mismatch = MockTransport::ok(web_http(&web_content("7728168971"), citations()));
        let mismatch_result = check_with_transport(&db, org, true, now, &mismatch, Some("test-token")).unwrap();
        assert!(mismatch_result["report"]["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("относится к другой организации")));
        assert_eq!(mismatch_result["report"]["ai"]["webSearchUsed"], false);
        assert_eq!(mismatch_result["report"]["facts"]["finance"].as_array().unwrap().len(), 1, "only local DaData finance remains");
        assert!(mismatch_result["report"]["sources"].as_array().unwrap().iter().all(|s| s["kind"] != "web_search"));

        // Missing provider annotations means no external facts are accepted.
        let no_citations = MockTransport::ok(web_http(&web_content("7707083893"), vec![]));
        let no_citation_result = check_with_transport(&db, org, true, now + 60, &no_citations, Some("test-token")).unwrap();
        assert!(no_citation_result["report"]["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("аннотации")));
        assert_eq!(no_citation_result["report"]["ai"]["webSearchUsed"], false);
        assert_eq!(no_citation_result["report"]["facts"]["legal"]["status"], "ACTIVE");

        // API errors are saved as limitations; local report is still returned; no retries.
        for code in [401u16, 402, 429, 500] {
            let failing = MockTransport::status(code);
            let result = check_with_transport(&db, org, true, now + 120 + code as i64, &failing, Some("test-token")).unwrap();
            assert_eq!(failing.requests.lock().unwrap().len(), 1, "no automatic retry");
            assert!(result["report"]["limitations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains(&format!("HTTP {code}"))), "code {code}");
            assert_eq!(result["report"]["status"], "partial");
            assert_eq!(result["report"]["facts"]["legal"]["status"], "ACTIVE");
        }
        let failed_usage: i64 = db.query_row("SELECT count(*) FROM ai_usage WHERE request_kind='counterparty_web_search' AND success=0", [], |r| r.get(0)).unwrap();
        assert!(failed_usage >= 4);
    }

    #[test]
    fn counterparty_web_result_cache_and_paid_model_controls() {
        let db = memory();
        enable_zveno(&db, true);
        let input = json!({"inn":"7707083893","ogrn":"1027700132195","kpp":"773601001","name":"ООО Тестовый Завод"});
        let transport = MockTransport::ok(web_http(&web_content("7707083893"), citations()));
        // Even a free model incurs a potentially paid web plugin request.
        let denied = crate::ai::counterparty_web_search_with_transport(&db, &transport, Some("test-token"), &input, false).unwrap_err();
        assert!(denied.contains("Платные AI-запросы"));
        assert!(transport.requests.lock().unwrap().is_empty());
        allow_paid_web(&db);
        let first = crate::ai::counterparty_web_search_with_transport(&db, &transport, Some("test-token"), &input, false).unwrap();
        assert_eq!(first["cached"], false);
        assert_eq!(first["paidModelUsed"], false);
        assert_eq!(first["webSearch"]["cost"]["estimatedCostRub"], 1.8);
        let second = crate::ai::counterparty_web_search_with_transport(&db, &transport, Some("test-token"), &input, false).unwrap();
        assert_eq!(second["cached"], true);
        assert_eq!(second["webSearch"]["cost"]["estimatedCostRub"], 0.0);
        assert_eq!(transport.requests.lock().unwrap().len(), 1, "AI response cache used");
        // Exhausted budget blocks new requests but not identical cached results.
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-monthly-paid-requests','1')", []).unwrap();
        assert!(crate::ai::counterparty_web_search_with_transport(&db, &transport, Some("test-token"), &input, true).is_err());
        assert_eq!(crate::ai::counterparty_web_search_with_transport(&db, &transport, Some("test-token"), &input, false).unwrap()["cached"], true);
        assert_eq!(transport.requests.lock().unwrap().len(), 1);
        // Renew explicit test allowance; economy mode continues to use free model.
        allow_paid_web(&db);
        let third = crate::ai::counterparty_web_search_with_transport(&db, &transport, Some("test-token"), &input, true).unwrap();
        assert_eq!(third["paidModelUsed"], false);
        assert_eq!(third["model"], "nvidia/nemotron-3-ultra-550b-a55b:free");
        // Explicit analytic + paid permission switches model.
        db.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES('ai-mode','analytic')", []).unwrap();
        let paid = crate::ai::counterparty_web_search_with_transport(&db, &transport, Some("test-token"), &input, true).unwrap();
        assert_eq!(paid["paidModelUsed"], true);
        assert_eq!(paid["model"], "deepseek/deepseek-v4.1-flash-1214");
        assert_eq!(paid["webSearch"]["cost"]["estimatedCostRub"], 1.8);
        assert_eq!(transport.requests.lock().unwrap().len(), 3);
        // no outgoing operations/mail are created by checks
        assert_eq!(db.query_row("SELECT count(*) FROM outgoing_operations", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}
