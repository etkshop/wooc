//! Conservative local equipment history over the canonical commercial read model.
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct EquipmentFilter {
    query: String,
    date_from: Option<String>,
    date_to: Option<String>,
    organization_id: Option<i64>,
    currency: Option<String>,
    vat_rate: Option<String>,
    offset: usize,
    limit: Option<usize>,
}

fn normalized(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}
// Common conservative identity: retain punctuation, suffixes and all
// technical tokens. Missing article/manufacturer is not a wildcard.
pub(super) fn product_identity(name: &str, article: &str, manufacturer: &str) -> (String,String,String) {
    (normalized(name), normalized(article), normalized(manufacturer))
}
// Technical variants are distinct even when extraction produces the same
// short name. Keep unknown attributes rather than guessing their meaning.
pub(super) type ProductVariant = (String,String,String,String,String);
pub(super) fn product_variant(name: &str, article: &str, manufacturer: &str, raw: &str, attributes: &Value) -> ProductVariant {
    let (name,article,manufacturer)=product_identity(name,article,manufacturer);
    let raw=if raw.trim().is_empty(){name.clone()}else{normalized(raw)};
    let mut technical=attributes.as_object().cloned().unwrap_or_default();
    for field in ["price","unitPrice","currency","vatRate","vatBasis","priceConfirmed"] {
        technical.remove(field);
    }
    (name,article,manufacturer,raw,Value::Object(technical).to_string())
}
// Search-only model spelling. Never use this as a product or price key:
 // separators may be meaningful in a manufacturer's part numbering.
fn model_search_key(s: &str) -> Option<String> {
    let s=s.trim();
    if s.chars().count()>80 || !s.chars().all(|c|c.is_alphanumeric() || c.is_whitespace() || matches!(c,'-'|'–'|'—'|'‐'|'‑')) {return None;}
    let compact:String=s.chars().filter(|c|c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if compact.chars().count()<4 || !compact.chars().any(char::is_alphabetic) || !compact.chars().any(|c|c.is_ascii_digit()) {return None;}
    Some(compact)
}
pub(super) fn alternate_model_spelling(a: &str,b: &str) -> bool {
    match (model_search_key(a),model_search_key(b)) {
        (Some(a),Some(b))=>a==b,
        _=>false,
    }
}
fn unit(s: &str) -> String {
    match normalized(s).as_str() {
        "шт" | "шт." | "штука" | "штук" => "шт".into(),
        other => other.to_string(),
    }
}
fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}
// invoice_parser stores decimal MAJOR units as TEXT. Never parse through f64.
fn price_minor(s: &str) -> Option<i64> {
    let clean = s.trim().replace(',', ".");
    let (a,b) = clean.split_once('.').unwrap_or((&clean, ""));
    if a.is_empty() || b.len()>2 || !a.bytes().chain(b.bytes()).all(|v| v.is_ascii_digit()) { return None; }
    let fraction = match b.len() { 0 => 0, 1 => b.parse::<i64>().ok()?.checked_mul(10)?, _ => b.parse().ok()? };
    a.parse::<i64>().ok()?.checked_mul(100)?.checked_add(fraction)
}

// Legacy document_intel "price" can mean a line total. Only an explicitly
// reviewed per-unit amount, currency and VAT basis may enter offer history.
fn verified_offer_price(fact:&Value,item:&Value)->Option<(i64,String,String)>{
    if field(fact,"classificationStatus")!="verified" {return None;}
    let attrs=item.get("attributes")?;
    if attrs["priceConfirmed"].as_bool()!=Some(true){return None;}
    let evidence=item.get("evidence")?.as_array()?;
    if !evidence.iter().any(|e|field(e,"field")=="manual:attributes"){return None;}
    let price=price_minor(field(attrs,"unitPrice"))?;
    let currency=field(attrs,"currency").trim().to_ascii_uppercase();
    if !matches!(currency.as_str(),"RUB"|"USD"|"EUR"|"CNY"|"KZT"){return None;}
    let vat=field(attrs,"vatRate").trim();
    let basis=field(attrs,"vatBasis");
    if !matches!(basis,"included"|"excluded"|"exempt"){return None;}
    if basis=="exempt" {
        if vat!="без НДС" {return None;}
    } else {
        let rate=vat.strip_suffix('%')?.parse::<u8>().ok()?;
        if rate>100{return None;}
    }
    Some((price,currency,format!("{vat} / {}",match basis{"included"=>"включён","excluded"=>"сверх цены",_=>"освобождение"})))
}

// Quantities use fixed-point millionths; never combine different units.
fn quantity_micros(s: &str) -> Option<i64> {
    let clean = s.trim().replace(',', ".");
    let (a,b) = clean.split_once('.').unwrap_or((&clean, ""));
    if a.is_empty() || b.len()>6 || !a.bytes().chain(b.bytes()).all(|v| v.is_ascii_digit()) { return None; }
    let fraction = if b.is_empty() {0} else {b.parse::<i64>().ok()?.checked_mul(10_i64.pow(6-b.len() as u32))?};
    let value = a.parse::<i64>().ok()?.checked_mul(1_000_000)?.checked_add(fraction)?;
    (value > 0).then_some(value)
}
#[derive(Default)]
struct DemandMonth {
    documents: BTreeSet<String>,
    quantity: i128,
    known: usize,
    unknown: usize,
}
#[derive(Default)]
struct Group {
    name: String,
    article: String,
    manufacturer: String,
    unit: String,
    currency: String,
    vat_rate: String,
    kind: String,
    prices: Vec<(i64, i64, String, i64)>,
    documents: BTreeSet<String>,
    sources: Vec<Value>,
    review: bool,
    demand: BTreeMap<String, DemandMonth>,
    seen_lines: BTreeSet<String>,
    alias: Option<String>,
}
// Reject obvious correspondence metadata rather than deleting extracted rows.
fn equipment_name_is_noise(name:&str)->bool{
    let n=name.trim().trim_start_matches(['-','–','—','№',' ']).to_lowercase();
    if n.is_empty()||!n.chars().any(char::is_alphabetic){return true;}
    if ["исх. №","исх №","вх. №","вх №","исходящий №","входящий №","исх. номер","вх. номер"].iter().any(|prefix|n.starts_with(prefix)){return true;}
    let words:Vec<_>=n.split_whitespace().collect();
    let months=["января","февраля","марта","апреля","мая","июня","июля","августа","сентября","октября","ноября","декабря"];
    words.len()>=2&&words.len()<=4&&words[0].parse::<u8>().is_ok_and(|d|d>=1&&d<=31)&&months.contains(&words[1])&&words[2..].iter().all(|w|w.trim_end_matches('.').parse::<u16>().is_ok()||matches!(*w,"г"|"г."|"года"))
}
#[cfg(test)]
fn collect(facts: &[Value], filter: &EquipmentFilter) -> Result<Value, String> {
    collect_with_aliases(facts, filter, &BTreeMap::new())
}

// Keep the legacy observation key stable so saved manual groups survive.
fn observation_key(fact:&Value,item:&Value)->String {
    let kind=field(fact,"documentType");
    let invoice=kind=="payment_invoice";
    let name=if field(item,"name").trim().is_empty(){field(item,"rawDescription")}else{field(item,"name")};
    let article=field(item,if invoice {"code"}else{"article"});
    let maker=field(item,"manufacturer");
    let u=unit(field(item,"unit"));
    let offer_price=if kind=="commercial_offer" && !u.is_empty(){verified_offer_price(fact,item)}else{None};
    let currency=if invoice {field(fact,"currency")}else{offer_price.as_ref().map(|p|p.1.as_str()).unwrap_or("")};
    let vat=if invoice {field(item,"vatRate")}else{offer_price.as_ref().map(|p|p.2.as_str()).unwrap_or("")};
    let (identity_name,identity_article,identity_maker)=product_identity(name,article,maker);
    json!([kind,identity_name,identity_article,identity_maker,u,currency,vat,
        if kind=="commercial_offer" && offer_price.is_some(){normalized(name)}else{normalized(field(item,"rawDescription"))},
        if offer_price.is_some(){let mut attrs=item["attributes"].clone();if let Some(obj)=attrs.as_object_mut(){for k in ["price","unitPrice","currency","vatRate","vatBasis"]{obj.remove(k);}}attrs}else{item["attributes"].clone()},
        if invoice {fact.pointer("/supplier/inn")}else{None}]).to_string()
}

pub(super) fn observation_alias<'a>(fact:&Value,item:&Value,aliases:&'a BTreeMap<String,String>)->Option<&'a str>{
    if aliases.is_empty(){return None;}
    aliases.get(&crate::ocr::sha256_hex(observation_key(fact,item).as_bytes())).map(String::as_str)
}

pub(super) fn product_query_matches(query:&str,name:&str,article:&str,maker:&str,alias:Option<&str>)->bool{
    normalized(&format!("{name} {article} {maker} {}",alias.unwrap_or(""))).contains(query)
        || alternate_model_spelling(query,article) || alternate_model_spelling(query,name)
}

// Only explicitly saved associations are expanded, without transitive guesses.
pub(super) fn matched_manual_groups<'a>(facts:impl IntoIterator<Item=&'a Value>,query:&str,aliases:&BTreeMap<String,String>)->BTreeSet<String>{
    let mut matched=BTreeSet::new();
    if aliases.is_empty(){return matched;}
    for fact in facts {
        if fact["included"].as_bool()!=Some(true){continue;}
        let kind=field(fact,"documentType");
        if !matches!((kind,field(fact,"direction")),("request","incoming")|("payment_invoice","outgoing_confirmed")|("commercial_offer","outgoing_confirmed")){continue;}
        for item in fact["items"].as_array().into_iter().flatten(){
            let Some(alias)=observation_alias(fact,item,aliases)else{continue;};
            let name=if field(item,"name").trim().is_empty(){field(item,"rawDescription")}else{field(item,"name")};
            if product_query_matches(query,name,field(item,if kind=="payment_invoice"{"code"}else{"article"}),field(item,"manufacturer"),Some(alias)){
                matched.insert(normalized(alias));
            }
        }
    }
    matched
}
pub(super) fn matches_manual_group(alias:Option<&str>,groups:&BTreeSet<String>)->bool{
    alias.is_some_and(|label|groups.contains(&normalized(label)))
}

fn collect_with_aliases(facts: &[Value], filter: &EquipmentFilter, aliases: &BTreeMap<String,String>) -> Result<Value, String> {
    let date = |v: &Option<String>| -> Result<Option<i64>, String> {
        v.as_deref().filter(|s| !s.is_empty()).map(|s| crate::commercial::date_to_unix_utc(s).ok_or_else(|| "Некорректная дата".to_string())).transpose()
    };
    let from = date(&filter.date_from)?;
    let to = date(&filter.date_to)?.map(|v| v+86399);
    if matches!((from,to),(Some(a),Some(b)) if a>b) { return Err("Начало периода позже окончания".into()); }
    let query = normalized(&filter.query);
    // Expand only explicitly saved groups, not inferred model equivalence.
    // Discover group names before applying the query to individual observations.
    let mut matched_aliases = BTreeSet::new();
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut skipped = 0usize;
    for fact in facts {
        if fact["included"].as_bool()!=Some(true) { continue; }
        let kind=field(fact,"documentType");
        let invoice=kind=="payment_invoice";
        if !(invoice && field(fact,"direction")=="outgoing_confirmed" || kind=="request" && field(fact,"direction")=="incoming" || kind=="commercial_offer" && field(fact,"direction")=="outgoing_confirmed") { continue; }
        let date=fact["dateUtc"].as_i64().unwrap_or(0);
        if from.is_some_and(|v| date<v) || to.is_some_and(|v| date>v) { continue; }
        let org=fact["organizationId"].as_i64();
        if filter.organization_id.is_some() && filter.organization_id!=org { continue; }
        let reference=field(fact,"reference");
        if reference.is_empty() { continue; }
        let Some(items)=fact["items"].as_array() else { continue; };
        for item in items {
            let name=if field(item,"name").trim().is_empty(){field(item,"rawDescription")}else{field(item,"name")};
            if equipment_name_is_noise(name) { skipped+=1; continue; }
            let article=field(item,if invoice {"code"}else{"article"});
            let maker=field(item,"manufacturer");
            let u=unit(field(item,"unit"));
            let offer_price=if kind=="commercial_offer" && !u.is_empty(){verified_offer_price(fact,item)}else{None};
            let currency=if invoice {field(fact,"currency")}else{offer_price.as_ref().map(|p|p.1.as_str()).unwrap_or("")};
            let vat=if invoice {field(item,"vatRate")}else{offer_price.as_ref().map(|p|p.2.as_str()).unwrap_or("")};
            if filter.currency.as_deref().is_some_and(|v| !v.is_empty() && v!=currency) || filter.vat_rate.as_deref().is_some_and(|v| !v.is_empty() && v!=vat) { continue; }
            
            // Keep name, article, manufacturer, raw description and attributes in
            // identity. Never strip voltage, punctuation or model suffixes.
            // Separate invoice and request observations rather than guessing aliases.
            let key=observation_key(fact,item);
            let identity=crate::ocr::sha256_hex(key.as_bytes());
            let alias=aliases.get(&identity);
            if !query.is_empty() && (normalized(&format!("{name} {article} {maker} {}",alias.map(String::as_str).unwrap_or(""))).contains(&query)
                || alternate_model_spelling(&query,article) || alternate_model_spelling(&query,name)) {
                if let Some(label)=alias { matched_aliases.insert(normalized(label)); }
            }
            // Manual labels are a non-destructive association, never a price merge.
            let entry=groups.entry(key.clone()).or_insert_with(|| Group {
                name:name.into(),article:article.into(),manufacturer:maker.into(),unit:u.clone(),
                currency:currency.into(),vat_rate:vat.into(),kind:kind.into(),
                alias:alias.cloned(),
                review:article.is_empty() || u.is_empty() || (!invoice && maker.is_empty()),..Default::default()
            });
            let ordinal=item["ordinal"].as_i64().unwrap_or(0);
            // The same canonical invoice revision may appear in multiple account groups.
            // Count it once across accounts; retain separate request/document identity.
            let line_id = if invoice {
                format!("invoice:{}:{}",fact["latestRevisionId"].as_i64().map(|v|v.to_string()).unwrap_or_else(||reference.to_string()),ordinal)
            } else { format!("{reference}:{ordinal}") };
            if !entry.seen_lines.insert(line_id) { continue; }
            entry.documents.insert(reference.into());
            if kind=="request" && date>0 {
                let month=crate::commercial::date_from_unix_utc(date).chars().take(7).collect::<String>();
                let bucket=entry.demand.entry(month).or_default();
                bucket.documents.insert(reference.into());
                match (!u.is_empty()).then(||quantity_micros(field(item,"quantity"))).flatten() {
                    Some(q)=>{bucket.quantity+=i128::from(q);bucket.known+=1;}
                    None=>bucket.unknown+=1,
                }
            }
            let price=if invoice && !currency.is_empty() && currency!="UNKNOWN" && !vat.is_empty() && !u.is_empty() {price_minor(field(item,"unitPrice"))}else{offer_price.as_ref().map(|p|p.0)};
            if let Some(p)=price { entry.prices.push((date,p,reference.into(),ordinal)); }
            entry.sources.push(json!({"reference":reference,"ordinal":ordinal,"dateUtc":date,"organizationId":org,
                "organizationName":fact["organizationName"],"quantity":item["quantity"],"priceMinor":price,
                "evidence":item.get("evidence"),"documentType":kind}));
        }
    }
    if !query.is_empty() {
        groups.retain(|_,g| normalized(&format!("{} {} {} {}",g.name,g.article,g.manufacturer,g.alias.as_deref().unwrap_or(""))).contains(&query)
            || alternate_model_spelling(&query,&g.article) || alternate_model_spelling(&query,&g.name)
            || g.alias.as_ref().is_some_and(|label|matched_aliases.contains(&normalized(label))));
    }
    let mut rows:Vec<Value>=groups.into_iter().map(|(key,mut g)|{
        g.prices.sort();
        let latest=g.prices.last().filter(|x| x.0>0);
        let mut sorted:Vec<i64>=g.prices.iter().map(|x|x.1).collect();sorted.sort_unstable();
        let n=sorted.len();
        let median=if n==0 {None}else{Some(((sorted[(n-1)/2] as i128+sorted[n/2] as i128)/2) as i64)};
        let mut months:BTreeMap<String,Vec<i64>>=BTreeMap::new();
        for (date,price,_,_) in &g.prices { if *date>0 {let d=crate::commercial::date_from_unix_utc(*date);months.entry(d.chars().take(7).collect()).or_default().push(*price);} }
        let dynamics:Vec<Value>=months.into_iter().map(|(month,mut p)|{p.sort_unstable();let n=p.len();json!({"month":month,"count":n,"medianMinor":((p[(n-1)/2] as i128+p[n/2] as i128)/2) as i64})}).collect();
        g.sources.sort_by(|a,b| b["dateUtc"].as_i64().cmp(&a["dateUtc"].as_i64()));
        let observations=g.sources.len();g.sources.truncate(50);
        let demand:Vec<Value>=g.demand.iter().map(|(month,b)|json!({
            "month":month,"requestCount":b.documents.len(),
            "quantityMicros":i64::try_from(b.quantity).ok().filter(|_|b.known>0),
            "knownQuantityLines":b.known,"unknownQuantityLines":b.unknown
        })).collect();
        let quantity=g.demand.values().map(|b|b.quantity).sum::<i128>();
        let known=g.demand.values().map(|b|b.known).sum::<usize>();
        let unknown=g.demand.values().map(|b|b.unknown).sum::<usize>();
        json!({"key":crate::ocr::sha256_hex(key.as_bytes()),"name":g.name,"article":g.article,"manufacturer":g.manufacturer,"unit":g.unit,
            "currency":g.currency,"vatRate":g.vat_rate,"documentType":g.kind,"requiresReview":g.review,"manualGroup":g.alias,
            "documentCount":g.documents.len(),"observations":observations,"priceCount":n,"minMinor":sorted.first(),"maxMinor":sorted.last(),
            "medianMinor":median,"lastMinor":latest.map(|x|x.1),"lastDateUtc":latest.map(|x|x.0),"dynamics":dynamics,"sources":g.sources,
            "demand":demand,"requestedQuantityMicros":i64::try_from(quantity).ok().filter(|_|known>0),
            "knownQuantityLines":known,"unknownQuantityLines":unknown,
            "seasonalityNote":"Частота запросов по месяцам, не прогноз. Сезонность не установлена без подтверждённой полноты истории."})
    }).collect();
    rows.sort_by(|a,b|b["documentCount"].as_u64().cmp(&a["documentCount"].as_u64()).then_with(||field(a,"name").cmp(field(b,"name"))).then_with(||field(a,"key").cmp(field(b,"key"))));
    let total=rows.len();let limit=filter.limit.unwrap_or(50).clamp(1,200);
    Ok(json!({"rows":rows.into_iter().skip(filter.offset).take(limit).collect::<Vec<_>>(),"total":total,"skipped":skipped,
        "isRevenue":false,"note":"Исторические цены выставленных счетов и вручную проверенных КП, не текущие и не закупочные. Счета и КП учитываются отдельно; неоднозначные суммы КП исключены. Медиана округлена вниз до минимальной денежной единицы."}))
}

#[tauri::command(async)]
pub(super) fn equipment_list(filter: Option<EquipmentFilter>, app_handle: tauri::AppHandle) -> Result<Value,String> {
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let facts=crate::commercial::equipment_facts(&db)?;
    let aliases=load_aliases(&db)?;
    collect_with_aliases(&facts,&filter.unwrap_or_default(),&aliases)
}

// A request hint is a historical candidate, not an assertion of interchangeable equipment.
fn request_history(db:&Connection,attachment_id:i64)->Result<Value,String>{
    use rusqlite::OptionalExtension;
    let document_id:Option<i64>=db.query_row("SELECT id FROM documents WHERE attachment_id=?1",[attachment_id],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    let Some(document_id)=document_id else{return Err("Документ не найден".into());};
    let facts=crate::commercial::equipment_facts(db)?;
    let request=facts.iter().find(|f|f["documentId"].as_i64()==Some(document_id) && field(f,"documentType")=="request" && field(f,"direction")=="incoming" && field(f,"classificationStatus")!="rejected" && field(f,"status")!="rejected");
    let Some(request)=request else{return Ok(json!({"items":[],"note":"Входящая заявка не определена по локальным данным."}));};
    // Require one linked, active CRM organization; never trust a guessed INN
    // or a customer name alone.
    let mut stmt=db.prepare("SELECT DISTINCT o.id FROM sales_request_sources s JOIN organization_messages m ON m.message_id=s.message_id JOIN organizations o ON o.id=m.organization_id WHERE s.request_id=?1 AND o.archived_at IS NULL AND o.merged_into_id IS NULL AND o.inn<>'0000000000'").map_err(|e|e.to_string())?;
    let ids=stmt.query_map([request["requestId"].as_i64().unwrap_or(0)],|r|r.get::<_,i64>(0)).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    let org=if ids.len()==1 && request["organizationId"].as_i64()==Some(ids[0]) {Some(ids[0])}else{None};
    let request_date=request["dateUtc"].as_i64().unwrap_or(0);
    if request_date<=0{return Ok(json!({"items":[],"note":"Дата заявки не подтверждена; историю до заявки определить нельзя."}));}
    let aliases=load_aliases(db)?;
    let history:Vec<Value>=facts.into_iter().filter(|f|f["dateUtc"].as_i64().is_some_and(|d|d>0 && d<=request_date)).collect();
    // Request items are taken from the current persisted document detail, not
    // from an arbitrary client-supplied query or from an email quote.
    let detail=crate::document_intel::document_detail(db,attachment_id)?;
    let mut result=Vec::new();
    let items=detail["items"].as_array().cloned().unwrap_or_default();
    for item in items.iter().take(30){
        let name=field(item,"name");let article=field(item,"article");let maker=field(item,"manufacturer");let u=unit(field(item,"unit"));
        if name.trim().is_empty() || u.is_empty(){continue;}
        let filter=EquipmentFilter{query:if article.trim().is_empty(){name.into()}else{article.into()},organization_id:org,limit:Some(200),..Default::default()};
        let rows=collect_with_aliases(&history,&filter,&aliases)?;
        let mut candidates=Vec::new();
        if let Some(rows)=rows["rows"].as_array(){
            for row in rows{
                if row["priceCount"].as_u64().unwrap_or(0)==0 || field(row,"unit")!=u {continue;}
                let name_match=normalized(name)==normalized(field(row,"name"));
                let code_match=!article.trim().is_empty() && normalized(article)==normalized(field(row,"article"));
                let alternate_code=!code_match && alternate_model_spelling(article,field(row,"article"));
                if !name_match && !code_match && !alternate_code{continue;}
                if !maker.is_empty() && !field(row,"manufacturer").is_empty() && normalized(maker)!=normalized(field(row,"manufacturer")){continue;}
                let matching=name_match && code_match;
                let mut candidate=row.clone();
                candidate["matchKind"]=json!(if matching{"name_and_article"}else if name_match{"name_only"}else if code_match{"article_only"}else{"alternate_article"});
                candidates.push(candidate);
            }
        }
        candidates.sort_by(|a,b| (field(b,"matchKind")=="name_and_article").cmp(&(field(a,"matchKind")=="name_and_article")).then_with(||b["lastDateUtc"].as_i64().cmp(&a["lastDateUtc"].as_i64())));
        candidates.truncate(5);
        result.push(json!({"itemId":item["id"],"name":name,"candidates":candidates}));
    }
    Ok(json!({"items":result,"organizationId":org,"note":if org.is_some(){"История по связанной организации до даты заявки. Сверьте исполнение, НДС и единицу; совпадение написания артикула не подтверждает эквивалентность. Цена не является текущей."}else{"Клиент однозначно не связан: показаны общие исторические кандидаты, не цены этого клиента."}}))
}

#[tauri::command(async)]
pub(super) fn equipment_request_history(attachment_id:i64,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    request_history(&db,attachment_id)
}

/// Recompute trusted aggregates locally; never accept arbitrary AI input from UI.
fn report_input(result:&Value)->Value {
    let rows:Vec<Value>=result["rows"].as_array().into_iter().flatten().take(6).map(|row|{
        let clip=|k:&str,n:usize|field(row,k).chars().take(n).collect::<String>();
        json!({"name":clip("name",120),"article":clip("article",60),"manufacturer":clip("manufacturer",60),
            "unit":clip("unit",24),"currency":clip("currency",8),"vatRate":clip("vatRate",40),"documentType":row["documentType"],
            "documentCount":row["documentCount"],"priceCount":row["priceCount"],"minMinor":row["minMinor"],
            "maxMinor":row["maxMinor"],"medianMinor":row["medianMinor"],"lastMinor":row["lastMinor"],
            "knownQuantityLines":row["knownQuantityLines"],"unknownQuantityLines":row["unknownQuantityLines"],
            "requestedQuantityMicros":row["requestedQuantityMicros"],"requiresReview":row["requiresReview"],
            "demand":row["demand"].as_array().into_iter().flatten().rev().take(6).map(|m|json!({"month":m["month"],"requestCount":m["requestCount"]})).collect::<Vec<_>>(),
            "priceDynamics":row["dynamics"].as_array().into_iter().flatten().rev().take(6).map(|m|json!({"month":m["month"],"count":m["count"],"medianMinor":m["medianMinor"]})).collect::<Vec<_>>()})
    }).collect();
    json!({"totalGroups":result["total"],"selectedGroups":rows.len(),"rows":rows,
        "amountUnit":"integer minor units","quantityUnit":"millionths of displayed unit",
        "scope":"Ограниченная выборка, цены исторические, не выручка; полнота архива не гарантирована."})
}
#[tauri::command(async)]
pub(super) fn equipment_ai_report(filter:Option<EquipmentFilter>,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let facts=crate::commercial::equipment_facts(&db)?;
    let aliases=load_aliases(&db)?;
    let mut filter=filter.unwrap_or_default();
    filter.limit=Some(6);
    let result=collect_with_aliases(&facts,&filter,&aliases)?;
    let input=report_input(&result);
    if input["selectedGroups"].as_u64()==Some(0){return Err("Нет позиций для AI-анализа.".into());}
    crate::ai::equipment_report_with_transport(&db,&crate::ai::CurlTransport,None,&input)
}

const ALIAS_SETTING: &str = "equipment-manual-groups-v1";
pub(super) fn load_aliases(db:&Connection)->Result<BTreeMap<String,String>,String>{
    use rusqlite::OptionalExtension;
    let raw:Option<String>=db.query_row("SELECT payload FROM settings WHERE key=?1",[ALIAS_SETTING],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    raw.map(|s|serde_json::from_str(&s).map_err(|e|e.to_string())).unwrap_or_else(||Ok(BTreeMap::new()))
}
#[tauri::command(async)]
pub(super) fn equipment_set_group(key:String,group:Option<String>,app_handle:tauri::AppHandle)->Result<(),String>{
    if key.len()!=64 || !key.bytes().all(|b|b.is_ascii_hexdigit()) {return Err("Некорректный идентификатор позиции".into());}
    let group=group.map(|s|s.trim().to_string()).filter(|s|!s.is_empty());
    if group.as_ref().is_some_and(|s|s.chars().count()>120 || s.chars().any(char::is_control)){return Err("Название группы: до 120 символов".into());}
    let mut db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e|e.to_string())?;
    let mut aliases=load_aliases(&tx)?;
    if let Some(label)=group {aliases.insert(key,label);}else{aliases.remove(&key);}
    if aliases.len()>20000{return Err("Превышен лимит ручных групп".into());}
    let payload=serde_json::to_string(&aliases).map_err(|e|e.to_string())?;
    tx.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,?2)",rusqlite::params![ALIAS_SETTING,payload]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e|e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_payload_excludes_sources_and_customer_details(){
        let input=report_input(&json!({"total":1,"rows":[{"name":"Мотор","sources":[{"organizationName":"SECRET","reference":"PRIVATE"}],"manualGroup":"SECRET","currency":"RUB","priceCount":2}]}));
        let text=input.to_string();
        assert!(!text.contains("SECRET") && !text.contains("PRIVATE"));
        assert_eq!(input["selectedGroups"],1);
    }
    #[test]
    fn correspondence_metadata_is_not_equipment(){
        for name in ["-26 октября","Исх. № 2607/01 от","Исх. № ОС-231-26 от","25 декабря 2026 г.","123"]{assert!(equipment_name_is_noise(name),"{name}");}
        for name in ["ТЭ-80-М 380В","А ТУ 16-526.010-73","Бензиновый генератор Zongshen PB 12003 E","ККТ-61А"]{assert!(!equipment_name_is_noise(name),"{name}");}
    }
    #[test]
    fn exact_decimal_and_units() {
        assert_eq!(price_minor("12.34"),Some(1234));
        assert_eq!(price_minor("12,3"),Some(1230));
        assert_eq!(price_minor("12.345"),None);
        assert_eq!(price_minor("-1"),None);
        assert_eq!(unit("ШТ."),"шт");
        assert_ne!(unit("компл"),unit("шт"));
    }
    #[test]
    fn offer_prices_require_explicit_manual_unit_price_currency_and_vat_basis(){
        let fact=json!({"classificationStatus":"verified"});
        let mut item=json!({"attributes":{"price":"1200","currency":"RUB","vatRate":"20%","vatBasis":"included"},"evidence":[{"field":"manual:attributes"}]});
        assert!(verified_offer_price(&fact,&item).is_none());
        item["attributes"]["unitPrice"]=json!("12.50");
        item["attributes"]["priceConfirmed"]=json!(true);
        assert_eq!(verified_offer_price(&fact,&item),Some((1250,"RUB".into(),"20% / включён".into())));
        item["evidence"]=json!([]);
        assert!(verified_offer_price(&fact,&item).is_none());
    }
    #[test]
    fn demand_counts_documents_and_exact_compatible_quantities() {
        let request=|reference:&str,unit:&str,qty:&str|json!({
            "included":true,"documentType":"request","direction":"incoming","reference":reference,
            "dateUtc":1700000000,"items":[{"name":"Мотор","article":"A","manufacturer":"Завод","unit":unit,"quantity":qty,"ordinal":1}]
        });
        let facts=vec![request("r1","шт.","2,5"),request("r2","шт","3"),request("r3","компл","1"),request("r4","шт","неизвестно")];
        let result=collect(&facts,&EquipmentFilter::default()).unwrap();
        assert_eq!(result["total"],2);
        let row=&result["rows"][0];
        assert_eq!(row["documentCount"],3);
        assert_eq!(row["requestedQuantityMicros"],5500000);
        assert_eq!(row["unknownQuantityLines"],1);
        assert_eq!(row["demand"][0]["requestCount"],3);
        assert_eq!(quantity_micros("1.1234567"),None);
    }
    #[test]
    fn manual_group_expansion_uses_stable_observation_keys() {
        let fact=json!({"included":true,"documentType":"request","direction":"incoming",
            "items":[{"name":"Контактор","article":"КТ-6023","unit":"шт"},{"name":"Пускатель","article":"B2","unit":"шт"}]});
        let items=fact["items"].as_array().unwrap();
        let aliases:BTreeMap<String,String>=items.iter().map(|i|(crate::ocr::sha256_hex(observation_key(&fact,i).as_bytes()),"Связанные товары".into())).collect();
        let groups=matched_manual_groups([&fact],"кт-6023",&aliases);
        assert!(matches_manual_group(observation_alias(&fact,&items[1],&aliases),&groups));
        assert!(matched_manual_groups([&fact],"чужой артикул",&aliases).is_empty());
        assert!(!matches_manual_group(None,&groups));
    }
    #[test]
    fn saved_groups_expand_search_without_merging_prices() {
        let invoice=|reference:&str,name:&str,code:&str,price:&str|json!({
            "included":true,"documentType":"payment_invoice","direction":"outgoing_confirmed","reference":reference,
            "currency":"RUB","dateUtc":1700000000,"organizationId":1,
            "items":[{"name":name,"code":code,"unit":"шт","vatRate":"20%","unitPrice":price,"ordinal":1}]
        });
        let facts=vec![invoice("1","Контактор КТ-6023","A1","10"),invoice("2","Пускатель","B2","20"),invoice("3","Мотор","C3","30")];
        let all=collect(&facts,&EquipmentFilter::default()).unwrap();
        let aliases:BTreeMap<String,String>=all["rows"].as_array().unwrap().iter()
            .filter(|r|field(r,"article")!="C3")
            .map(|r|(field(r,"key").to_string(),"Ручная группа".to_string())).collect();
        let result=collect_with_aliases(&facts,&EquipmentFilter{query:"КТ-6023".into(),..Default::default()},&aliases).unwrap();
        assert_eq!(result["total"],2);
        let prices:BTreeSet<i64>=result["rows"].as_array().unwrap().iter().map(|r|r["medianMinor"].as_i64().unwrap()).collect();
        assert_eq!(prices,BTreeSet::from([1000,2000]));
    }
    #[test]
    fn distinct_variants_currency_and_vat_are_not_merged() {
        let invoice=|reference:&str,name:&str,currency:&str,vat:&str,price:&str|json!({
            "included":true,"documentType":"payment_invoice","direction":"outgoing_confirmed","reference":reference,
            "currency":currency,"dateUtc":1700000000,"organizationId":1,
            "items":[{"name":name,"code":"A","unit":"шт","vatRate":vat,"unitPrice":price,"ordinal":1}]
        });
        let facts=vec![invoice("1","Мотор 220В","RUB","20%","10"),invoice("2","Мотор 220В","RUB","20%","20"),invoice("3","Мотор 380В","RUB","20%","30"),invoice("4","Мотор 220В","USD","20%","40"),invoice("5","Мотор 220В","RUB","0%","50")];
        let result=collect(&facts,&EquipmentFilter::default()).unwrap();
        assert_eq!(result["total"],4);
        assert_eq!(result["rows"][0]["medianMinor"],1500);
        assert_eq!(result["rows"][0]["documentCount"],2);
    }
}

#[cfg(test)]
mod identity_tests {
    use super::product_identity;
    #[test]
    fn identity_normalizes_spacing_and_case_without_losing_specifications() {
        let base=product_identity("Контактор  КТ-6023 380В", "КТ-6023", "Завод");
        assert_eq!(base,product_identity(" контактор КТ-6023 380в ", " кт-6023 ", "завод"));
        assert_ne!(base,product_identity("Контактор КТ-6023 220В","КТ-6023","Завод"));
        assert_ne!(base,product_identity("Контактор КТ-6023 380В","КТ-6023А","Завод"));
        assert_ne!(base,product_identity("Контактор КТ-6023 380В","КТ-6023","Другой завод"));
        assert_ne!(base,product_identity("Контактор КТ-6023 380В","КТ-6023",""));
    }
}

#[cfg(test)]
mod variant_tests {
    use super::*;
    #[test]
    fn technical_attributes_and_original_description_distinguish_variants() {
        let a=product_variant("Контактор","КТ-6023","Завод","Контактор",&json!({"voltage":"380В","price":"100"}));
        assert_eq!(a,product_variant(" контактор ","кт-6023","завод","контактор",&json!({"voltage":"380В","price":"200"})));
        assert_ne!(a,product_variant("Контактор","КТ-6023","Завод","Контактор",&json!({"voltage":"220В"})));
        assert_ne!(a,product_variant("Контактор","КТ-6023","Завод","Контактор 380В",&json!({"voltage":"380В"})));
        assert_ne!(a,product_variant("Контактор","КТ-6023","Завод","Контактор",&json!({})));
    }
}

#[cfg(test)]
mod model_search_tests {
    use super::*;
    #[test]
    fn alternate_spelling_is_search_only_and_preserves_suffixes_and_symbols() {
        assert!(alternate_model_spelling("КТ 6023","кт-6023"));
        assert!(alternate_model_spelling("КТ6023","КТ‑6023"));
        assert!(!alternate_model_spelling("КТ6023","КТ6023А"));
        assert!(!alternate_model_spelling("КТ6023 380В","КТ6023 220В"));
        assert!(!alternate_model_spelling("АБ12/3","АБ123"));
        assert!(!alternate_model_spelling("6023","6023"));
        assert_ne!(product_identity("КТ 6023","",""),product_identity("КТ-6023","",""));
    }
}
