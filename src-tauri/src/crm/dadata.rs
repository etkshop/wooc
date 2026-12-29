//! DaData integration for organization lookup and enrichment. Only explicit search
//! parameters leave the app; tokens stay in Keychain and responses are cached.
use crate::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::io::Write;

const DADATA_SUGGEST_URL: &str = "https://suggestions.dadata.ru/suggestions/api/4_1/rs/suggest/party";
const DADATA_FIND_URL: &str = "https://suggestions.dadata.ru/suggestions/api/4_1/rs/findById/party";
const DADATA_TTL: i64 = 30 * 24 * 60 * 60;
const DADATA_EMPTY_TTL: i64 = 7 * 24 * 60 * 60;

fn err(e: impl ToString) -> String {
    e.to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DadataSuggestion {
    pub name: Option<String>,
    pub short_name: Option<String>,
    pub full_name: Option<String>,
    pub inn: Option<String>,
    pub kpp: Option<String>,
    pub ogrn: Option<String>,
    pub address: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub federal_district: Option<String>,
    pub website: Option<String>,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DadataSearchResult {
    pub suggestions: Vec<DadataSuggestion>,
    pub cached: bool,
}

fn json_str(value: &serde_json::Value, path: &[&str]) -> Option<String> {
    let mut cur = value;
    for key in path {
        cur = cur.get(*key)?;
    }
    cur.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn first_str(value: &serde_json::Value, paths: &[&[&str]]) -> Option<String> {
    paths.iter().find_map(|p| json_str(value, p))
}

pub(crate) fn parse_dadata_response(body: &serde_json::Value) -> Vec<DadataSuggestion> {
    let Some(items) = body.get("suggestions").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for item in items {
        let data = item.get("data").unwrap_or(item);
        let short_name = first_str(data, &[&["name", "short_with_opf"], &["name", "short"], &["short_name"]])
            .or_else(|| json_str(item, &["value"]));
        let name = first_str(data, &[&["name", "full_with_opf"], &["name", "full"], &["name", "short_with_opf"]]);
        let inn = first_str(data, &[&["inn"]]);
        let kpp = first_str(data, &[&["kpp"]]);
        let ogrn = first_str(data, &[&["ogrn"]]);
        let address = first_str(
            data,
            &[
                &["address", "value"],
                &["address", "unrestricted_value"],
                &["address", "data", "source"],
            ],
        );
        let typed_region = first_str(data, &[
            &["address", "data", "region_with_type"], &["region_with_type"],
        ]);
        let bare_region = first_str(data, &[
            &["address", "data", "region"], &["region"],
        ]);
        let region = typed_region.as_deref().and_then(crate::crm::normalize_region)
            .or_else(|| bare_region.as_deref().and_then(crate::crm::normalize_region))
            .or(typed_region).or(bare_region);
        let city = first_str(
            data,
            &[
                &["city"],
                &["city_with_type"],
                &["address", "data", "city"],
                &["address", "data", "city_with_type"],
                &["settlement"],
            ],
        );
        let federal_district = first_str(
            data,
            &[
                &["federal_district"],
                &["address", "data", "federal_district"],
            ],
        );
        let website = first_str(data, &[&["website"], &["site"]]);
        if name.is_none() && short_name.is_none() && inn.is_none() {
            continue;
        }
        let key = format!("{}|{}|{}", inn.clone().unwrap_or_default(), kpp.clone().unwrap_or_default(), short_name.clone().unwrap_or_default());
        if !seen.insert(key) {
            continue;
        }
        out.push(DadataSuggestion {
            name,
            short_name,
            full_name: first_str(data, &[&["name", "full_with_opf"], &["name", "full"]]),
            inn,
            kpp,
            ogrn,
            address,
            region,
            city,
            federal_district,
            website,
        });
    }
    out
}

fn cache_key(endpoint: &str, query: &str) -> String {
    format!("{endpoint}:{}", query.trim().to_lowercase())
}

fn read_cache(db: &Connection, key: &str) -> Result<Option<Vec<DadataSuggestion>>, String> {
    let row: Option<(String, i64)> = db
        .query_row(
            "SELECT payload_json,expires_at FROM crm_dadata_cache WHERE cache_key=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(err)?;
    let Some((payload, expires_at)) = row else {
        return Ok(None);
    };
    let now: i64 = db
        .query_row("SELECT unixepoch()", [], |r| r.get(0))
        .unwrap_or(0);
    if expires_at <= now {
        return Ok(None);
    }
    let value: serde_json::Value = serde_json::from_str(&payload).map_err(err)?;
    Ok(Some(parse_dadata_response(&value)))
}

fn write_cache(db: &Connection, key: &str, endpoint: &str, body: &serde_json::Value, ttl: i64) -> Result<(), String> {
    db.execute(
        "INSERT INTO crm_dadata_cache(cache_key,endpoint,payload_json,fetched_at,expires_at)
         VALUES(?1,?2,?3,unixepoch(),unixepoch()+?4)
         ON CONFLICT(cache_key) DO UPDATE SET endpoint=excluded.endpoint,payload_json=excluded.payload_json,fetched_at=excluded.fetched_at,expires_at=excluded.expires_at",
        params![key, endpoint, body.to_string(), ttl],
    )
    .map_err(err)?;
    Ok(())
}

fn curl_program() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "/usr/bin/curl"
    }
    #[cfg(target_os = "windows")]
    {
        "curl.exe"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "curl"
    }
}

fn curl_dadata(token: &str, url: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    let token = secrets::validate_dadata_token(token)?;
    let mut child = crate::background_process::command(curl_program())
        .args([
            "--silent",
            "--show-error",
            "--max-time",
            "15",
            "--write-out",
            "\n%{http_code}",
            "--config",
            "-",
            "--header",
            "Content-Type: application/json",
            "--data",
            &body.to_string(),
            url,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| "Нет связи с DaData".to_string())?;
    {
        let mut input = child.stdin.take().ok_or_else(|| "DaData input unavailable".to_string())?;
        write!(input, "header = \"Authorization: Token {token}\"\n").map_err(err)?;
    }
    let output = child.wait_with_output().map_err(|_| "Нет связи с DaData".to_string())?;
    if !output.status.success() && output.stdout.is_empty() {
        return Err("Нет связи с DaData".into());
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let (body_text, code) = match raw.rsplit_once('\n') {
        Some((body, code)) => (body, code.trim()),
        None => (raw.as_ref(), ""),
    };
    map_dadata_http(code, body_text)
}

fn map_dadata_http(code: &str, body_text: &str) -> Result<serde_json::Value, String> {
    match code {
        "200" => serde_json::from_str(body_text).map_err(|_| "Некорректный ответ DaData".to_string()),
        "401" | "403" => Err("DaData отклонил ключ доступа. Проверьте ключ в настройках".into()),
        "429" => Err("Превышен лимит запросов DaData. Попробуйте позже".into()),
        "400" | "404" => Err("DaData не нашёл организацию по запросу".into()),
        "" => Err("Нет связи с DaData".into()),
        _ => Err(format!("Ошибка DaData (HTTP {code})")),
    }
}

fn is_id_query(query: &str) -> bool {
    matches!(query.len(), 10 | 12 | 13 | 15) && query.chars().all(|c| c.is_ascii_digit())
}

pub(super) fn suggest(
    db: &Connection,
    token: &str,
    query: &str,
    mode: Option<&str>,
) -> Result<DadataSearchResult, String> {
    let query = query.trim();
    if query.len() < 2 {
        return Err("Введите ИНН, ОГРН или название организации".into());
    }
    let digits: String = query.chars().filter(|c| c.is_ascii_digit()).collect();
    let by_id = match mode {
        Some("id") => true,
        Some("name") => false,
        _ => is_id_query(&digits) && digits.len() == query.chars().filter(|c| !matches!(c, ' ' | '-')).count(),
    };
    let (endpoint, url, request, lookup) = if by_id {
        (
            "findById/party",
            DADATA_FIND_URL,
            serde_json::json!({"query": digits, "count": 10}),
            digits.clone(),
        )
    } else {
        (
            "suggest/party",
            DADATA_SUGGEST_URL,
            serde_json::json!({"query": query, "count": 10}),
            query.to_string(),
        )
    };
    let key = cache_key(endpoint, &lookup);
    if let Some(cached) = read_cache(db, &key)? {
        return Ok(DadataSearchResult {
            suggestions: cached,
            cached: true,
        });
    }
    let token = secrets::validate_dadata_token(token)?;
    let body = curl_dadata(&token, url, &request)?;
    let suggestions = parse_dadata_response(&body);
    let ttl = if suggestions.is_empty() { DADATA_EMPTY_TTL } else { DADATA_TTL };
    write_cache(db, &key, endpoint, &body, ttl)?;
    Ok(DadataSearchResult {
        suggestions,
        cached: false,
    })
}

#[tauri::command(async)]
pub(crate) fn crm_dadata_suggest(
    query: String,
    mode: Option<String>,
    app_handle: tauri::AppHandle,
) -> Result<DadataSearchResult, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let token = secrets::read_dadata_token(&db, &secrets::KeychainStore)?
        .ok_or_else(|| "Укажите ключ DaData в настройках".to_string())?;
    suggest(&db, &token, &query, mode.as_deref())
}

fn field_is_manual(db: &Connection, org_id: i64, field: &str) -> Result<bool, String> {
    let source: Option<String> = db
        .query_row(
            "SELECT source FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field=?2",
            params![org_id, field],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    Ok(source.as_deref() == Some("manual"))
}

/// Applies only explicitly selected fields from a previously previewed suggestion.
#[tauri::command(async)]
pub(crate) fn crm_dadata_apply(
    organization_id: i64,
    suggestion: DadataSuggestion,
    fields: Vec<String>,
    overwrite_manual: Option<bool>,
    app_handle: tauri::AppHandle,
) -> Result<crate::crm::OrganizationDetail, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    apply_suggestion(&mut db, organization_id, suggestion, fields, overwrite_manual)
}

pub(super) fn apply_suggestion(
    db: &mut Connection,
    organization_id: i64,
    suggestion: DadataSuggestion,
    fields: Vec<String>,
    overwrite_manual: Option<bool>,
) -> Result<crate::crm::OrganizationDetail, String> {
    if fields.is_empty() {
        return Err("Выберите поля для заполнения".into());
    }
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let _ = crate::crm::organization_detail(&tx, organization_id)?;
    let mut map: std::collections::BTreeMap<&str, Option<String>> = std::collections::BTreeMap::new();
    for field in &fields {
        match field.as_str() {
            "name" => {
                map.insert("name", suggestion.name.clone().or_else(|| suggestion.short_name.clone()));
            }
            "shortName" | "short_name" => {
                map.insert("short_name", suggestion.short_name.clone().or_else(|| suggestion.name.clone()));
            }
            "kpp" => {
                let value = suggestion.kpp.as_deref().map(crate::crm::normalize_req).filter(|v| !v.is_empty());
                if let Some(v) = &value {
                    if !crate::crm::is_valid_kpp(v) {
                        return Err("DaData вернул некорректный КПП".into());
                    }
                }
                map.insert("kpp", value);
            }
            "ogrn" => {
                let value = suggestion.ogrn.as_deref().map(crate::crm::normalize_req).filter(|v| !v.is_empty());
                if let Some(v) = &value {
                    if !crate::crm::is_valid_ogrn(v) {
                        return Err("DaData вернул некорректный ОГРН".into());
                    }
                }
                map.insert("ogrn", value);
            }
            "legalAddress" | "legal_address" => {
                map.insert("legal_address", suggestion.address.clone());
            }
            "region" => {
                let value = suggestion.region.clone().map(|v| crate::crm::normalize_region(&v).unwrap_or(v));
                map.insert("region", value);
            }
            "city" => {
                map.insert("city", suggestion.city.clone());
            }
            "federalDistrict" | "federal_district" => {
                map.insert("federal_district", suggestion.federal_district.clone());
            }
            "website" => {
                map.insert("website", suggestion.website.clone());
            }
            _ => return Err(format!("Неизвестное поле: {field}")),
        }
    }
    if overwrite_manual != Some(true) {
        let mut manual_fields = Vec::new();
        for column in map.keys() {
            if field_is_manual(&tx, organization_id, column)? {
                manual_fields.push(*column);
            }
        }
        if !manual_fields.is_empty() {
            return Err(format!("Поля изменены вручную ({}). Подтвердите перезапись выбранных полей.", manual_fields.join(", ")));
        }
    }
    for (column, value) in &map {
        let sql = format!("UPDATE organizations SET {column}=?2,updated_at=unixepoch(),data_updated_at=unixepoch() WHERE id=?1");
        tx.execute(&sql, params![organization_id, value]).map_err(err)?;
        tx.execute(
            "INSERT INTO crm_field_sources(entity_type,entity_id,field,source,confidence,updated_at) VALUES('organization',?1,?2,'dadata',1.0,unixepoch())
             ON CONFLICT(entity_type,entity_id,field) DO UPDATE SET source='dadata',updated_at=excluded.updated_at",
            params![organization_id, column],
        )
        .map_err(err)?;
    }
    if let Some(website) = suggestion.website.as_deref() {
        if let Some(domain) = crate::crm::normalize_org_domain(website) {
            tx.execute(
                "INSERT OR IGNORE INTO crm_organization_domains(organization_id,domain,source) VALUES(?1,?2,'dadata')",
                params![organization_id, domain],
            )
            .map_err(err)?;
        }
    }
    if fields.iter().any(|f| matches!(f.as_str(), "region" | "legalAddress" | "legal_address")) {
        crate::crm::refresh_org_region_and_manager_hints(
            &tx,
            organization_id,
            suggestion.region.as_deref(),
            suggestion.address.as_deref(),
            true,
        )?;
    }
    let detail = crate::crm::organization_detail(&tx, organization_id)?;
    tx.commit().map_err(err)?;
    Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dadata_branch_suggestions_without_duplicates() {
        let body = serde_json::json!({"suggestions":[
            {"value":"ПАО СБЕРБАНК","data":{"inn":"7707083893","kpp":"773601001","ogrn":"1027700132195","name":{"full_with_opf":"ПУБЛИЧНОЕ АКЦИОНЕРНОЕ ОБЩЕСТВО СБЕРБАНК","short_with_opf":"ПАО СБЕРБАНК"},"address":{"value":"Москва"},"region":"Москва","city":"Москва","federal_district":"ЦФО"}},
            {"value":"ПАО СБЕРБАНК","data":{"inn":"7707083893","kpp":"773601001","ogrn":"1027700132195","name":{"short_with_opf":"ПАО СБЕРБАНК"}}}
        ]});
        let list = parse_dadata_response(&body);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].inn.as_deref(), Some("7707083893"));
        assert_eq!(list[0].city.as_deref(), Some("Москва"));
    }

    #[test]
    fn dadata_prefers_full_region_and_normalizes_short_field() {
        let body=serde_json::json!({"suggestions":[
            {"value":"ООО Пример","data":{"inn":"2466290387","address":{"data":{"region":"Красноярский","region_with_type":"Красноярский край"}}}},
            {"value":"ООО Пример 2","data":{"inn":"7707083893","region":"Свердловская"}}
        ]});
        let items=parse_dadata_response(&body);
        assert_eq!(items[0].region.as_deref(),Some("Красноярский край"));
        assert_eq!(items[1].region.as_deref(),Some("Свердловская область"));
    }

    #[test]
    fn cache_roundtrip_expires() {
        let db = open_cache(std::path::Path::new(":memory:")).unwrap();
        let body = serde_json::json!({"suggestions":[]});
        write_cache(&db, "k", "suggest/party", &body, 100).unwrap();
        assert_eq!(read_cache(&db, "k").unwrap().unwrap().len(), 0);
        db.execute("UPDATE crm_dadata_cache SET expires_at=0 WHERE cache_key='k'", []).unwrap();
        assert!(read_cache(&db, "k").unwrap().is_none());
    }
    #[test]
    fn apply_suggestion_protects_manual_fields_and_validates_values() {
        let mut db = open_cache(std::path::Path::new(":memory:")).unwrap();
        let org = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("Ручное имя".into()), kpp: Some("773601001".into()), ..Default::default()
        }).unwrap();
        db.execute("INSERT INTO crm_field_sources(entity_type,entity_id,field,source) VALUES('organization',?1,'name','manual') ON CONFLICT(entity_type,entity_id,field) DO UPDATE SET source='manual'", [org.id]).unwrap();
        let suggestion = DadataSuggestion {
            name: Some("Из DaData".into()), short_name: Some("Кратко".into()), full_name: None, inn: Some("7707083893".into()),
            kpp: Some("773601001".into()), ogrn: Some("1027700132195".into()), address: Some("Москва, ул. Тестовая, 1".into()),
            region: Some("Москва".into()), city: Some("Москва".into()), federal_district: Some("ЦФО".into()),
            website: Some("https://example.ru".into()),
        };
        let err = apply_suggestion(&mut db, org.id, suggestion.clone(), vec!["name".into(), "city".into()], None).unwrap_err();
        assert!(err.contains("вручную"), "{err}");
        let detail = crate::crm::entities::organization_detail(&db, org.id).unwrap();
        assert_eq!(detail.name.as_deref(), Some("Ручное имя"));
        assert!(detail.city.is_none(), "transaction must not partially apply fields");

        let detail = apply_suggestion(&mut db, org.id, suggestion.clone(), vec!["name".into(), "city".into(), "website".into()], Some(true)).unwrap();
        assert_eq!(detail.name.as_deref(), Some("Из DaData"));
        assert_eq!(detail.city.as_deref(), Some("Москва"));
        assert!(detail.domains.iter().any(|d| d == "example.ru"));
        let source: String = db.query_row("SELECT source FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='name'", [org.id], |r| r.get(0)).unwrap();
        assert_eq!(source, "dadata");

        let mut bad_kpp = suggestion.clone();
        bad_kpp.kpp = Some("12345".into());
        assert!(apply_suggestion(&mut db, org.id, bad_kpp, vec!["kpp".into()], Some(true)).unwrap_err().contains("КПП"));
        let mut bad_ogrn = suggestion.clone();
        bad_ogrn.ogrn = Some("1234567890123".into());
        assert!(apply_suggestion(&mut db, org.id, bad_ogrn, vec!["ogrn".into()], Some(true)).unwrap_err().contains("ОГРН"));
        assert!(apply_suggestion(&mut db, org.id, suggestion, vec![], None).unwrap_err().contains("Выберите поля"));
        assert!(apply_suggestion(&mut db, org.id, DadataSuggestion::default(), vec!["unknown".into()], None).unwrap_err().contains("Неизвестное поле"));
    }

    #[test]
    fn http_errors_and_cache_do_not_require_network_or_keychain() {
        assert!(map_dadata_http("429", "").unwrap_err().contains("лимит"));
        assert!(map_dadata_http("401", "").unwrap_err().contains("ключ"));
        assert!(map_dadata_http("403", "").unwrap_err().contains("ключ"));
        assert!(map_dadata_http("400", "").unwrap_err().contains("не нашёл"));
        assert!(map_dadata_http("404", "").unwrap_err().contains("не нашёл"));
        assert!(map_dadata_http("", "").unwrap_err().contains("Нет связи"));
        assert!(map_dadata_http("500", "").unwrap_err().contains("HTTP 500"));
        assert!(map_dadata_http("200", "not-json").unwrap_err().contains("Некорректный ответ"));
        assert!(map_dadata_http("200", "{\"suggestions\":[]}").is_ok());

        let db = open_cache(std::path::Path::new(":memory:")).unwrap();
        let body = serde_json::json!({"suggestions":[{"value":"ООО Тест","data":{"inn":"7707083893","name":{"short_with_opf":"ООО Тест"}}}]});
        let key = cache_key("suggest/party", "тест");
        write_cache(&db, &key, "suggest/party", &body, 100).unwrap();
        let result = suggest(&db, "", "тест", Some("name")).unwrap();
        assert!(result.cached);
        assert_eq!(result.suggestions.len(), 1);
        assert!(suggest(&db, "", "x", Some("name")).unwrap_err().contains("Введите"));
        assert!(suggest(&db, "bad token", "неизвестная", Some("name")).unwrap_err().contains("Некорректный ключ"));
    }

}
