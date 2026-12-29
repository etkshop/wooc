//! Deterministic classification and conservative extraction of commercial
//! document fields and line items. Runs after document extraction/OCR and
//! stores provenance in existing sales_request_* / document_* tables.
use crate::invoice_parser;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) const VERSION: &str = "1";
const MAX_TEXT: usize = 400_000;
const MAX_ITEMS: usize = 500;
const MAX_FIELDS_CHARS: usize = 500;

pub(super) fn migrate_review(db: Connection) -> Result<Connection, String> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if version >= 24 {
        return Ok(db);
    }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        db.execute_batch(include_str!("../migrations/0024_sales_manual_edits.sql")).map_err(|e| e.to_string())?;
        db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(24)", []).map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=24;").map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => { db.execute_batch("COMMIT;").map_err(|e| e.to_string())?; Ok(db) }
        Err(error) => { let _ = db.execute_batch("ROLLBACK;"); Err(error) }
    }
}

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if version >= 22 {
        return Ok(db);
    }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        let has_document_id: bool = db
            .query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('sales_requests') WHERE name='document_id')", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if !has_document_id {
            db.execute("ALTER TABLE sales_requests ADD COLUMN document_id INTEGER REFERENCES documents(id) ON DELETE CASCADE", [])
                .map_err(|e| e.to_string())?;
        }
        db.execute_batch(include_str!("../migrations/0022_document_intel.sql")).map_err(|e| e.to_string())?;
        db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(22)", []).map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=22;").map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => { db.execute_batch("COMMIT;").map_err(|e| e.to_string())?; Ok(db) }
        Err(error) => { let _ = db.execute_batch("ROLLBACK;"); Err(error) }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(super) struct EvidenceDraft {
    pub field: String,
    pub block_id: Option<i64>,
    pub cell_id: Option<i64>,
    pub excerpt: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(super) struct ItemDraft {
    pub ordinal: i64,
    pub raw_description: String,
    pub name: Option<String>,
    pub article: Option<String>,
    pub manufacturer: Option<String>,
    pub quantity: Option<String>,
    pub unit: Option<String>,
    pub attributes_json: String,
    pub confidence: f64,
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct FieldDraft {
    pub field: String,
    pub value: String,
    pub block_id: Option<i64>,
    pub cell_id: Option<i64>,
    pub excerpt: String,
    #[serde(default)]
    pub manual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_value: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(super) struct Analysis {
    pub kind: String,
    pub confidence: f64,
    pub reasons: Vec<String>,
    pub customer_name: Option<String>,
    pub external_number: Option<String>,
    pub requested_delivery_date: Option<String>,
    pub fields: Vec<FieldDraft>,
    pub items: Vec<ItemDraft>,
    pub fingerprint: String,
}

#[derive(Clone)]
struct BlockRef { id: i64, text: String, #[allow(dead_code)] locator: String }
#[derive(Clone)]
struct CellRef { id: i64, table_id: i64, row: i64, column: i64, text: String, #[allow(dead_code)] locator: String }

fn clip(text: &str, max: usize) -> String { text.chars().take(max).collect() }

fn lower(text: &str) -> String { text.to_lowercase() }

fn clean_value(value: &str) -> Option<String> {
    let v = value.trim().trim_matches(|c: char| matches!(c, ':' | '-' | '—' | '–' | ',' | ';' | '|' | '.')).trim();
    if v.is_empty() || v.chars().count() > MAX_FIELDS_CHARS { None } else { Some(v.to_string()) }
}

fn after_label<'a>(line: &'a str, labels: &[&str]) -> Option<&'a str> {
    let lower_line = line.to_lowercase();
    for label in labels {
        if let Some(pos) = lower_line.find(label) {
            let after = &line[pos + label.len()..];
            let after = after.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '-' | '—' | '№'));
            if !after.trim().is_empty() {
                return Some(after);
            }
        }
    }
    None
}

fn find_document_number(lines: &[&str]) -> Option<String> {
    for line in lines {
        if let Some(value) = extract_number_after(line, &["заявка", "заявке", "счет", "счёт", "кп", "договор", "контракт", "спецификация", "приложение", "№", "номер"]) {
            return Some(value);
        }
    }
    None
}
fn extract_number_after(line: &str, markers: &[&str]) -> Option<String> {
    let lower_line = line.to_lowercase();
    for marker in markers {
        if let Some(pos) = lower_line.find(marker) {
            let start = pos + marker.len();
            let tail = line.get(start..)?;
            // For the literal number sign, skip whitespace only; for word labels require a number sign or ":".
            if *marker != "№" && *marker != "номер" {
                let trimmed = tail.trim_start();
                if !trimmed.starts_with('№') { continue; }
            }
            let tail = tail.trim_start_matches(|c: char| c.is_whitespace() || c == '№' || c == ':' || c == '.' || c == '-');
            let token: String = tail.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '/' | '-' | '_')).collect();
            let token = token.trim_matches('-').trim_end_matches('.').to_string();
            if token.chars().any(|c| c.is_ascii_digit()) && token.chars().count() <= 60 && !token.is_empty() {
                return Some(token);
            }
        }
    }
    None
}

fn find_customer_name(lines: &[&str]) -> Option<String> {
    let labels = ["покупатель", "заказчик", "клиент", "контрагент", "организация"];
    for line in lines {
        if let Some(value) = after_label(line, &labels) {
            let value = value.split(" ИНН").next().unwrap_or(value);
            let value = value.split(" КПП").next().unwrap_or(value);
            if let Some(clean) = clean_value(value) {
                if clean.chars().any(|c| c.is_alphabetic()) { return Some(clean); }
            }
        }
    }
    for line in lines {
        let t = line.trim();
        let lower_t = t.to_lowercase();
        if ["ооо ", "ооо\"", "ооо «", "ао ", "зао ", "пао ", "ип ", "общество с ограниченной", "акционерное общество"]
            .iter().any(|prefix| lower_t.starts_with(prefix))
        {
            if let Some(clean) = clean_value(t.split(" ИНН").next().unwrap_or(t)) { return Some(clean); }
        }
    }
    None
}

fn find_delivery_date(lines: &[&str]) -> Option<String> {
    let labels = ["срок поставки", "дата поставки", "поставить до", "поставка до", "доставить до", "нужно до", "срок:"];
    for line in lines {
        let lower_line = line.to_lowercase();
        if labels.iter().any(|label| lower_line.contains(label)) {
            for word in line.split_whitespace() {
                let token = word.trim_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != '-');
                let digits = token.chars().filter(|c| c.is_ascii_digit()).count();
                if digits >= 6 && (token.contains('.') || token.contains('-')) {
                    if let Some(clean) = clean_value(token) { return Some(clean); }
                }
            }
        }
    }
    None
}

fn expected_kind(text_lower: &str) -> Vec<(&'static str, f64, &'static str)> {
    let mut scores = Vec::new();
    let has = |needle: &str| text_lower.contains(needle);
    if has("счет на оплату") || has("счёт на оплату") || has("счет-фактура") || has("invoice") {
        scores.push(("invoice", 0.95, "найдены реквизиты счёта"));
    }
    if has("коммерческое предложение") || has("прайс-лист") || has("прайс лист") {
        scores.push(("commercial_offer", 0.9, "найдено коммерческое предложение"));
    }
    if has("договор") || has("контракт") || has("соглашение") {
        let strong = has("договор №") || has("договор поставки") || has("стороны") || has("предмет договора");
        scores.push(("contract", if strong { 0.9 } else { 0.72 }, "найдены признаки договора"));
    }
    if has("спецификация") || (has("приложение №") && has("наименование")) {
        scores.push(("specification", 0.86, "найдена спецификация"));
    }
    if has("заявка") || has("заявку") || has("просим ") || has("запрос ") || has("требуется ") || has("необходимо ") || has("заказать") {
        scores.push(("request", 0.85, "найдены признаки заявки/запроса"));
    }
    if has("заказ №") || has("заказ на поставку") || has("заказ на выполнение") {
        scores.push(("request", 0.82, "найден заказ/заявка"));
    }
    if has("подшипник") || has("артикул") && has("количество") && (has("шт") || has("ед")) {
        scores.push(("request", 0.6, "найдена таблица товарных позиций"));
    }
    if has("карточка предприятия") || has("банковские реквизиты") || (has("реквизиты") && has("инн")) {
        scores.push(("unknown", 0.55, "найдены реквизиты организации (вне 5 основных типов)"));
    }
    scores
}

fn parse_items_from_cells(cells: &[CellRef]) -> Vec<ItemDraft> {
    let mut by_table: BTreeMap<i64, Vec<&CellRef>> = BTreeMap::new();
    for cell in cells { by_table.entry(cell.table_id).or_default().push(cell); }
    let mut items = Vec::new();
    for (_table, mut table_cells) in by_table {
        table_cells.sort_by_key(|c| (c.row, c.column));
        let max_row = table_cells.iter().map(|c| c.row).max().unwrap_or(0);
        // Pick the first plausible header row (within first 3 rows).
        let mut header: Option<(i64, BTreeMap<String, i64>)> = None;
        for row in 1..=max_row.min(3) {
            let row_cells: Vec<_> = table_cells.iter().copied().filter(|c| c.row == row).collect();
            let mut columns = BTreeMap::new();
            for cell in &row_cells {
                let l = cell.text.to_lowercase();
                let key = if l.contains("артикул") || l.contains("код") { Some("article") }
                    else if l.contains("наименован") || l.contains("товар") || l.contains("описан") || l.contains("услуг") { Some("name") }
                    else if l.contains("кол-во") || l.contains("колич") || l.contains("qty") { Some("quantity") }
                    else if l.contains("ед.") || l.contains("ед.изм") || l.contains("единиц") || l.contains("unit") { Some("unit") }
                    else if l.contains("производ") || l.contains("бренд") || l.contains("manufact") { Some("manufacturer") }
                    else if l.contains("цена") || l.contains("стоимост") || l.contains("сумма") { Some("price") }
                    else { None };
                if let Some(key) = key { columns.insert(key.to_string(), cell.column); }
            }
            if columns.contains_key("name") && columns.len() >= 2 {
                header = Some((row, columns));
                break;
            }
        }
        let Some((header_row, columns)) = header else { continue; };
        for row in (header_row + 1)..=max_row {
            let row_cells: Vec<_> = table_cells.iter().copied().filter(|c| c.row == row).collect();
            if row_cells.is_empty() { continue; }
            let get = |field: &str| -> Option<String> {
                let column = columns.get(field)?;
                row_cells.iter().find(|c| c.column == *column).and_then(|c| clean_value(&c.text))
            };
            let name = get("name");
            let raw = row_cells.iter().map(|c| c.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" | ");
            if raw.trim().is_empty() { continue; }
            // Skip repeated header rows and pure separators.
            if name.as_deref().is_some_and(|n| { let l = n.to_lowercase(); l.contains("наименован") || l.contains("товар") || l.contains("описан") }) { continue; }
            let article = get("article");
            let quantity = get("quantity");
            let unit = get("unit");
            let manufacturer = get("manufacturer");
            let price = get("price");
            let mut evidence = Vec::new();
            let cells_for = |field: &str, value: Option<&String>| -> Option<EvidenceDraft> {
                let column = *columns.get(field)?;
                let cell = row_cells.iter().find(|c| c.column == column)?;
                Some(EvidenceDraft {
                    field: field.into(), block_id: None, cell_id: Some(cell.id),
                    excerpt: clip(value.map(String::as_str).unwrap_or(&cell.text), 240),
                })
            };
            if let Some(e) = cells_for("name", name.as_ref()) { evidence.push(e); }
            if let Some(e) = cells_for("article", article.as_ref()) { evidence.push(e); }
            if let Some(e) = cells_for("quantity", quantity.as_ref()) { evidence.push(e); }
            if let Some(e) = cells_for("unit", unit.as_ref()) { evidence.push(e); }
            if let Some(e) = cells_for("manufacturer", manufacturer.as_ref()) { evidence.push(e); }
            if let Some(e) = cells_for("price", price.as_ref()) { evidence.push(e); }
            if name.is_none() && article.is_none() && quantity.is_none() { continue; }
            let mut attrs = serde_json::Map::new();
            if let Some(price) = price { attrs.insert("price".into(), serde_json::json!(price)); }
            let confidence = if name.is_some() && quantity.is_some() { 0.9 } else { 0.7 };
            items.push(ItemDraft {
                ordinal: (items.len() + 1) as i64,
                raw_description: clip(&raw, 500),
                name: name.map(|v| clip(&v, 300)),
                article: article.map(|v| clip(&v, 100)),
                manufacturer: manufacturer.map(|v| clip(&v, 200)),
                quantity: quantity.map(|v| clip(&v, 60)),
                unit: unit.map(|v| clip(&v, 40)),
                attributes_json: if attrs.is_empty() { "{}".into() } else { serde_json::Value::Object(attrs).to_string() },
                confidence,
                evidence,
            });
            if items.len() >= MAX_ITEMS { break; }
        }
    }
    items
}

fn unit_token(token: &str) -> bool {
    let t = token.trim_matches(|c: char| !c.is_alphabetic() && c != '.').to_lowercase();
    matches!(t.as_str(), "шт" | "шт." | "компл" | "комплект" | "ед" | "ед." | "м" | "мм" | "кг" | "г" | "л" | "мл" | "упак" | "уп" | "пар" | "рул" | "км" | "т" | "час" | "ч")
}

fn parse_items_from_blocks(blocks: &[BlockRef]) -> Vec<ItemDraft> {
    let mut items = Vec::new();
    for block in blocks {
        for line in block.text.lines() {
            let original = line.trim();
            if original.len() < 4 || original.len() > 500 { continue; }
            let original_lower = original.to_lowercase();
            if ["итого", "всего", "подпись", "с уважением", "наименование", "артикул", "количество", "цена", "сумма"].iter().any(|h| original_lower.starts_with(h)) { continue; }
            let item_line = if let Some((prefix, rest)) = original.split_once(':') {
                let pl = prefix.to_lowercase();
                if ["просим", "поставить", "заказать", "перечень", "позиции", "товары", "требуется", "необходимо"].iter().any(|k| pl.contains(k)) && rest.trim().chars().any(|c| c.is_alphabetic()) { rest.trim() } else { original }
            } else { original };
            let trimmed = item_line;
            if trimmed.len() < 4 { continue; }
            let lower_line = trimmed.to_lowercase();
            if ["итого", "всего", "подпись", "с уважением", "наименование", "артикул", "количество", "цена", "сумма"].iter().any(|h| lower_line.starts_with(h)) { continue; }
            let words: Vec<&str> = trimmed.split_whitespace().collect();
            let mut quantity = None;
            let mut unit = None;
            let mut quantity_index = None;
            for (i, word) in words.iter().enumerate() {
                let token = word.trim_matches(|c: char| matches!(c, ',' | ';' | '.' | '(' | ')'));
                if token.chars().next().is_some_and(|c| c.is_ascii_digit()) && token.chars().any(|c| c.is_ascii_digit()) && token.len() <= 12 {
                    let next_unit = words.get(i + 1).copied().map(|w| w.trim_matches(|c: char| matches!(c, ',' | ';' | '.' | '(' | ')'))).unwrap_or("");
                    if next_unit.is_empty() { continue; }
                    let unit_head = next_unit.split_whitespace().next().unwrap_or(next_unit);
                    if unit_token(unit_head) {
                        quantity = Some(token.to_string());
                        unit = Some(unit_head.trim_matches(|c: char| !c.is_alphabetic() && c != '.').to_string());
                        quantity_index = Some(i);
                        break;
                    }
                }
            }
            let Some(q_index) = quantity_index else { continue; };
            if q_index < 1 { continue; }
            let name_part = words[..q_index].join(" ");
            let name_part = name_part.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ')' || c == ' ').trim();
            if name_part.chars().filter(|c| c.is_alphabetic()).count() < 2 { continue; }
            let explicit_article = after_label(trimmed, &["артикул", "код"]);
            let explicit_manufacturer = after_label(trimmed, &["производитель", "бренд"]);
            let article = explicit_article.and_then(|v| clean_value(v.split_whitespace().next().unwrap_or("")));
            let manufacturer = explicit_manufacturer.and_then(|v| clean_value(v.split("  ").next().unwrap_or(v)));
            let mut attrs = serde_json::Map::new();
            if let Some(pos) = lower_line.find("цена") {
                let price_part = trimmed[pos..].trim();
                if let Some(token) = price_part.split_whitespace().find(|w| w.chars().any(|c| c.is_ascii_digit())) {
                    attrs.insert("price".into(), serde_json::json!(token));
                }
            }
            items.push(ItemDraft {
                ordinal: (items.len() + 1) as i64,
                raw_description: clip(original, 500),
                name: Some(clip(name_part.trim_end_matches(|c: char| matches!(c, ',' | ';' | ':' | '-')), 300)),
                article: article.map(|v| clip(&v, 100)),
                manufacturer: manufacturer.map(|v| clip(&v, 200)),
                quantity,
                unit,
                attributes_json: if attrs.is_empty() { "{}".into() } else { serde_json::Value::Object(attrs).to_string() },
                confidence: 0.6,
                evidence: vec![EvidenceDraft {
                    field: "raw_description".into(),
                    block_id: Some(block.id), cell_id: None,
                    excerpt: clip(trimmed, 240),
                }],
            });
            if items.len() >= MAX_ITEMS { break; }
        }
        if items.len() >= MAX_ITEMS { break; }
    }
    items
}

fn analyze(blocks: &[BlockRef], cells: &[CellRef], ocr_pages: &[(i64, String, String)]) -> Analysis {
    let mut all_text = String::new();
    for block in blocks { all_text.push_str(&block.text); all_text.push('\n'); }
    for (_, text, _) in ocr_pages { all_text.push_str(text); all_text.push('\n'); }
    for cell in cells { all_text.push_str(&cell.text); all_text.push('\n'); }
    let text = clip(&all_text, MAX_TEXT);
    let lower_text = lower(&text);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut scores = expected_kind(&lower_text);
    let mut reasons = Vec::new();
    let (kind, confidence) = if scores.is_empty() {
        ("unknown".to_string(), 0.2)
    } else {
        scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        for (_, _, reason) in &scores { reasons.push((*reason).to_string()); }
        let (kind, conf, _) = scores[0];
        (kind.to_string(), conf)
    };
    let mut fields = Vec::new();
    let mut push_field = |field: &str, value: Option<String>, evidence_text: Option<(&str, Option<i64>)>| -> Option<String> {
        let value = value?;
        let (excerpt, block_id) = evidence_text.map(|(e, id)| (clip(e, 240), id)).unwrap_or_else(|| (clip(&value, 240), None));
        fields.push(FieldDraft { field: field.into(), value: value.clone(), block_id, cell_id: None, excerpt, manual: false, original_value: None });
        Some(value)
    };
    let find_block = |needle: &str| -> Option<i64> {
        blocks.iter().find(|b| b.text.to_lowercase().contains(needle)).map(|b| b.id)
    };
    let external_number = if kind == "invoice" {
        invoice_parser::parse(&text).map(|i| i.number)
    } else { None };
    let external_number = push_field(
        "external_number",
        external_number.or_else(|| find_document_number(&lines)),
        find_block("№").or_else(|| find_block("номер")).map(|id| {
            let excerpt = blocks.iter().find(|b| b.id == id).map(|b| b.text.as_str()).unwrap_or("");
            (excerpt, Some(id))
        }),
    );
    let customer = find_customer_name(&lines);
    let customer_name = push_field(
        "customer_name",
        customer,
        ["покупатель", "заказчик", "клиент", "контрагент", "организация"]
            .iter().find_map(|label| {
                let id = find_block(label)?;
                let excerpt = blocks.iter().find(|b| b.id == id).map(|b| b.text.as_str()).unwrap_or("");
                Some((excerpt, Some(id)))
            }),
    );
    let delivery = find_delivery_date(&lines);
    let requested_delivery_date = push_field(
        "requested_delivery_date",
        delivery,
        find_block("поставк").or_else(|| find_block("доставк")).map(|id| {
            let excerpt = blocks.iter().find(|b| b.id == id).map(|b| b.text.as_str()).unwrap_or("");
            (excerpt, Some(id))
        }),
    );
    // Requisites are only recognized from explicit labels/existing helper.
    let inns = crate::inn::find_labeled_inns(&text);
    if !inns.is_empty() {
        let evidence = lines.iter().find(|line| crate::inn::find_labeled_inns(line).iter().any(|i| i == &inns[0])).copied();
        push_field("inn", Some(inns.join(",")), evidence.map(|e| (e, find_block("инн"))));
    }
    let kpps: Vec<String> = lines.iter().filter_map(|line| {
        if let Some(value) = after_label(line, &["кпп"]) {
            let digits: String = value.chars().take_while(|c| c.is_ascii_digit()).collect();
            (digits.len() == 9).then_some(digits)
        } else { None }
    }).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    if !kpps.is_empty() { push_field("kpp", Some(kpps.join(",")), lines.iter().find(|l| l.to_lowercase().contains("кпп")).map(|e| (*e, find_block("кпп")))); }
    let ogrns: Vec<String> = lines.iter().filter_map(|line| {
        if let Some(value) = after_label(line, &["огрн"]) {
            let digits: String = value.chars().take_while(|c| c.is_ascii_digit()).collect();
            (digits.len() == 13 || digits.len() == 15).then_some(digits)
        } else { None }
    }).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    if !ogrns.is_empty() { push_field("ogrn", Some(ogrns.join(",")), lines.iter().find(|l| l.to_lowercase().contains("огрн")).map(|e| (*e, find_block("огрн")))); }
    let mut field_from_labels = |field: &str, labels: &[&str]| -> Option<String> {
        for line in &lines {
            if let Some(value) = after_label(line, labels) {
                if let Some(clean) = clean_value(value) {
                    if clean.chars().any(|c| c.is_alphanumeric()) {
                        return push_field(field, Some(clean), Some((line, find_block(&line.to_lowercase()))));
                    }
                }
            }
        }
        None
    };
    field_from_labels("address", &["юридический адрес", "фактический адрес", "адрес"]);
    field_from_labels("payment_terms", &["условия оплаты", "порядок оплаты", "оплата в течение", "предоплата", "отсрочка платежа"]);
    field_from_labels("delivery_terms", &["условия поставки", "условия доставки", "самовывоз", "отгрузка"]);
    field_from_labels("offer_validity", &["предложение действительно до", "действительно до", "срок действия предложения"]);
    field_from_labels("contract_subject", &["предмет договора", "предмет контракта"]);
    field_from_labels("currency", &["валюта"]);

    let mut items = parse_items_from_cells(cells);
    if items.is_empty() {
        items = parse_items_from_blocks(blocks);
    }
    if items.is_empty() && !ocr_pages.is_empty() {
        let pseudo: Vec<BlockRef> = ocr_pages.iter().map(|(_, text, _)| BlockRef { id: 0, text: text.clone(), locator: "{}".into() }).collect();
        items = parse_items_from_blocks(&pseudo);
        // OCR evidence has no document_blocks id; keep extracted text in evidence excerpt only.
        for item in &mut items { for e in &mut item.evidence { e.block_id = None; } }
    }
    let fingerprint = crate::ocr::sha256_hex(format!("{}|{}|{}|{}|{}|{:?}", kind, confidence, external_number.clone().unwrap_or_default(), customer_name.clone().unwrap_or_default(), requested_delivery_date.clone().unwrap_or_default(), items).as_bytes());
    Analysis {
        kind,
        confidence,
        reasons,
        customer_name,
        external_number,
        requested_delivery_date,
        fields,
        items,
        fingerprint,
    }
}

fn message_for_document(db: &Connection, document_id: i64) -> Result<String, String> {
    db.query_row(
        "SELECT a.message_id FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=?1",
        [document_id], |r| r.get(0),
    ).map_err(|e| e.to_string())
}

fn load_sources(db: &Connection, document_id: i64) -> Result<(Vec<BlockRef>, Vec<CellRef>, Vec<(i64, String, String)>, Option<i64>), String> {
    let extraction: Option<i64> = db
        .query_row(
            "SELECT id FROM document_extractions WHERE document_id=?1 AND status='completed' ORDER BY id DESC LIMIT 1",
            [document_id], |r| r.get(0),
        ).optional().map_err(|e| e.to_string())?;
    let mut blocks = Vec::new();
    let mut cells = Vec::new();
    if let Some(extraction_id) = extraction {
        let mut stmt = db.prepare(
            "SELECT id,text,locator_json FROM document_blocks WHERE extraction_id=?1 AND kind IN ('page','paragraph','ocr-line') ORDER BY ordinal LIMIT 2000",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([extraction_id], |r| Ok(BlockRef { id: r.get(0)?, text: r.get(1)?, locator: r.get(2)? })).map_err(|e| e.to_string())?;
        for row in rows { blocks.push(row.map_err(|e| e.to_string())?); }
        let mut stmt = db.prepare(
            "SELECT c.id,c.table_id,c.row_index,c.column_index,coalesce(c.raw_text,''),t.locator_json FROM document_cells c JOIN document_tables t ON t.id=c.table_id JOIN document_extractions e ON e.id=t.extraction_id WHERE e.document_id=?1 AND e.status='completed' ORDER BY t.id,c.row_index,c.column_index LIMIT 5000",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([document_id], |r| Ok(CellRef {
            id: r.get(0)?, table_id: r.get(1)?, row: r.get(2)?, column: r.get(3)?, text: r.get(4)?, locator: r.get(5)?,
        })).map_err(|e| e.to_string())?;
        for row in rows { cells.push(row.map_err(|e| e.to_string())?); }
    }
    let mut stmt = db.prepare(
        "SELECT p.id,p.text,r.id FROM ocr_pages p JOIN ocr_runs r ON r.id=p.run_id WHERE r.document_id=?1 AND r.status='completed' AND p.status<>'rejected' ORDER BY p.page_number LIMIT 100",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([document_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))).map_err(|e| e.to_string())?;
    let mut ocr = Vec::new();
    for row in rows {
        let (page_id, text, run_id) = row.map_err(|e| e.to_string())?;
        ocr.push((page_id, text, serde_json::json!({"ocr_run_id": run_id}).to_string()));
    }
    Ok((blocks, cells, ocr, extraction))
}

const KNOWN_FIELDS: &[&str] = &[
    "customer_name", "external_number", "requested_delivery_date", "address",
    "payment_terms", "delivery_terms", "offer_validity", "contract_subject",
    "currency", "inn", "kpp", "ogrn",
];

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(super) struct FieldEdit {
    pub field: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ItemEdit {
    pub id: i64,
    pub name: Option<String>,
    pub article: Option<String>,
    pub manufacturer: Option<String>,
    pub quantity: Option<String>,
    pub unit: Option<String>,
    pub attributes: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct DocumentEditInput {
    pub status: Option<String>,
    pub fields: Vec<FieldEdit>,
    pub items: Vec<ItemEdit>,
}

struct ManualOverrides {
    status: Option<String>,
    fields: BTreeMap<String, (String, Option<String>)>,
    items: BTreeMap<i64, (serde_json::Value, Option<String>)>,
}

fn load_overrides(db: &Connection, document_id: i64) -> Result<ManualOverrides, String> {
    let mut overrides = ManualOverrides { status: None, fields: BTreeMap::new(), items: BTreeMap::new() };
    let mut stmt = db
        .prepare("SELECT entity,target_key,value_json,original_json FROM sales_manual_edits WHERE document_id=?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([document_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (entity, key, value_json, original_json) = row.map_err(|e| e.to_string())?;
        match entity.as_str() {
            "classification" if key == "status" => {
                overrides.status = Some(serde_json::from_str::<String>(&value_json).unwrap_or_else(|_| value_json.trim_matches('"').to_string()));
            }
            "field" => {
                let value = serde_json::from_str::<String>(&value_json).unwrap_or_else(|_| value_json.trim_matches('"').to_string());
                let original = original_json.and_then(|raw| serde_json::from_str::<String>(&raw).ok());
                overrides.fields.insert(key, (value, original));
            }
            "item" => {
                let value: serde_json::Value = serde_json::from_str(&value_json).unwrap_or(serde_json::Value::Null);
                let original: Option<serde_json::Value> = original_json.and_then(|raw| serde_json::from_str(&raw).ok());
                if let Ok(id) = key.parse::<i64>() {
                    overrides.items.insert(id, (value, original.map(|v| v.to_string())));
                }
            }
            _ => {}
        }
    }
    Ok(overrides)
}

fn upsert_manual_edit(
    db: &Connection,
    document_id: i64,
    entity: &str,
    key: &str,
    value_json: &str,
    original_json: Option<&str>,
) -> Result<(), String> {
    db.execute(
        "INSERT INTO sales_manual_edits(document_id,entity,target_key,value_json,original_json,updated_at) VALUES(?1,?2,?3,?4,?5,unixepoch())
         ON CONFLICT(document_id,entity,target_key) DO UPDATE SET value_json=excluded.value_json,updated_at=excluded.updated_at",
        params![document_id, entity, key, value_json, original_json],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

fn field_effective(fields: &[FieldDraft], name: &str) -> Option<String> {
    fields.iter().find(|f| f.field == name).map(|f| f.value.trim().to_string()).filter(|v| !v.is_empty())
}

fn core_field_column(field: &str) -> Option<&'static str> {
    match field {
        "customer_name" => Some("customer_name"),
        "external_number" => Some("external_number"),
        "requested_delivery_date" => Some("requested_delivery_date"),
        _ => None,
    }
}

fn write_revision(db: &Connection, request_id: i64, classification_id: i64) -> Result<bool, String> {
    let (kind, confidence, status, fields_json, customer, number, delivery): (String, f64, String, String, Option<String>, Option<String>, Option<String>) = db
        .query_row(
            "SELECT c.kind,c.confidence,c.status,c.fields_json,r.customer_name,r.external_number,r.requested_delivery_date FROM document_classifications c JOIN sales_requests r ON r.document_id=c.document_id WHERE c.id=?1 AND r.id=?2",
            params![classification_id, request_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        ).map_err(|e| e.to_string())?;
    let fields: serde_json::Value = serde_json::from_str(&fields_json).unwrap_or_else(|_| serde_json::json!([]));
    let mut item_stmt = db.prepare(
        "SELECT i.id,i.ordinal,i.raw_description,i.name,i.article,i.manufacturer,i.quantity,i.unit,i.attributes_json,i.confidence,
                (SELECT json_group_array(json_object('field',e.field,'blockId',e.block_id,'cellId',e.cell_id,'excerpt',e.excerpt)) FROM sales_item_evidence e WHERE e.item_id=i.id)
         FROM sales_request_items i WHERE i.request_id=?1 ORDER BY i.ordinal",
    ).map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let rows = item_stmt.query_map([request_id], |r| {
        Ok(serde_json::json!({
            "id": r.get::<_,i64>(0)?, "ordinal": r.get::<_,i64>(1)?, "rawDescription": r.get::<_,String>(2)?,
            "name": r.get::<_,Option<String>>(3)?, "article": r.get::<_,Option<String>>(4)?,
            "manufacturer": r.get::<_,Option<String>>(5)?, "quantity": r.get::<_,Option<String>>(6)?,
            "unit": r.get::<_,Option<String>>(7)?,
            "attributes": serde_json::from_str::<serde_json::Value>(&r.get::<_,String>(8)?).unwrap_or(serde_json::json!({})),
            "confidence": r.get::<_,f64>(9)?,
            "evidence": serde_json::from_str::<serde_json::Value>(&r.get::<_,String>(10)?).unwrap_or_else(|_| serde_json::json!([])),
        }))
    }).map_err(|e| e.to_string())?;
    for row in rows { items.push(row.map_err(|e| e.to_string())?); }
    let snapshot = serde_json::json!({
        "classificationId": classification_id, "kind": kind, "confidence": confidence, "status": status,
        "customerName": customer, "externalNumber": number, "requestedDeliveryDate": delivery,
        "fields": fields, "items": items,
    }).to_string();
    let previous: Option<String> = db
        .query_row("SELECT snapshot_json FROM sales_request_revisions WHERE request_id=?1 ORDER BY id DESC LIMIT 1", [request_id], |r| r.get(0))
        .optional().map_err(|e| e.to_string())?;
    if previous.as_deref() != Some(snapshot.as_str()) {
        db.execute("INSERT INTO sales_request_revisions(request_id,snapshot_json) VALUES(?1,?2)", params![request_id, snapshot]).map_err(|e| e.to_string())?;
        Ok(true)
    } else { Ok(false) }
}

fn ensure_source(db: &Connection, request_id: i64, message_id: &str, extraction_id: Option<i64>) -> Result<i64, String> {
    let existing: Option<i64> = db
        .query_row("SELECT id FROM sales_request_sources WHERE request_id=?1 ORDER BY id LIMIT 1", [request_id], |r| r.get(0))
        .optional().map_err(|e| e.to_string())?;
    if let Some(id) = existing { return Ok(id); }
    db.execute("INSERT INTO sales_request_sources(request_id,message_id,extraction_id) VALUES(?1,?2,?3)", params![request_id, message_id, extraction_id]).map_err(|e| e.to_string())?;
    Ok(db.last_insert_rowid())
}

#[derive(Clone)]
struct DbItem {
    id: i64,
    ordinal: i64,
    raw_description: String,
    name: Option<String>,
    article: Option<String>,
    manufacturer: Option<String>,
    quantity: Option<String>,
    unit: Option<String>,
    attributes_json: String,
    confidence: f64,
}

fn save_analysis(db: &mut Connection, document_id: i64, extraction_id: Option<i64>, analysis: &Analysis, force: bool) -> Result<bool, String> {
    let message_id = message_for_document(db, document_id)?;
    let existing: Option<(i64, String)> = db
        .query_row("SELECT id,fingerprint FROM document_classifications WHERE document_id=?1", [document_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional().map_err(|e| e.to_string())?;
    if !force {
        if let Some((_, fingerprint)) = &existing {
            if fingerprint == &analysis.fingerprint { return Ok(false); }
        }
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let overrides = load_overrides(&tx, document_id)?;
    let existing_class: Option<(i64, String)> = tx
        .query_row("SELECT id,status FROM document_classifications WHERE document_id=?1", [document_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional().map_err(|e| e.to_string())?;
    let existing_request: Option<i64> = tx.query_row("SELECT id FROM sales_requests WHERE document_id=?1", [document_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;

    let mut fields = analysis.fields.clone();
    for (name, (value, original)) in &overrides.fields {
        if let Some(field) = fields.iter_mut().find(|f| &f.field == name) {
            let orig = field.original_value.clone().or_else(|| original.clone()).or_else(|| Some(field.value.clone()));
            field.original_value = orig;
            field.value = value.clone();
            field.manual = true;
            field.excerpt = "Manual edit".into();
        } else {
            fields.push(FieldDraft {
                field: name.clone(), value: value.clone(), block_id: None, cell_id: None,
                excerpt: "Manual edit".into(), manual: true, original_value: original.clone(),
            });
        }
    }
    let status = overrides.status.clone().or_else(|| existing_class.as_ref().map(|(_, s)| s.clone()).filter(|s| s != "auto")).unwrap_or_else(|| "auto".into());
    let customer_name = field_effective(&fields, "customer_name");
    let external_number = field_effective(&fields, "external_number");
    let requested_delivery_date = field_effective(&fields, "requested_delivery_date");

    let classification_id = if let Some((id, _)) = &existing_class {
        tx.execute(
            "UPDATE document_classifications SET extraction_id=?2,kind=?3,confidence=?4,reasons_json=?5,fields_json=?6,fingerprint=?7,version=?8,status=?9,updated_at=unixepoch() WHERE id=?1",
            params![id, extraction_id, analysis.kind, analysis.confidence, serde_json::to_string(&analysis.reasons).unwrap_or_else(|_| "[]".into()), serde_json::to_string(&fields).unwrap_or_else(|_| "[]".into()), analysis.fingerprint, VERSION, status],
        ).map_err(|e| e.to_string())?;
        *id
    } else {
        tx.execute(
            "INSERT INTO document_classifications(document_id,extraction_id,kind,confidence,reasons_json,fields_json,fingerprint,version,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![document_id, extraction_id, analysis.kind, analysis.confidence, serde_json::to_string(&analysis.reasons).unwrap_or_else(|_| "[]".into()), serde_json::to_string(&fields).unwrap_or_else(|_| "[]".into()), analysis.fingerprint, VERSION, status],
        ).map_err(|e| e.to_string())?;
        tx.last_insert_rowid()
    };

    let request_id = if let Some(request_id) = existing_request {
        tx.execute(
            "UPDATE sales_requests SET customer_name=?2,external_number=?3,requested_delivery_date=?4 WHERE id=?1",
            params![request_id, customer_name, external_number, requested_delivery_date],
        ).map_err(|e| e.to_string())?;
        request_id
    } else {
        let run_id: i64 = {
            let existing_run: Option<i64> = tx.query_row(
                "SELECT id FROM analysis_runs WHERE message_id=?1 AND provider='local-rules' AND prompt_version=?2 ORDER BY id DESC LIMIT 1",
                params![message_id, format!("doc-intel-{VERSION}")], |r| r.get(0),
            ).optional().map_err(|e| e.to_string())?;
            match existing_run {
                Some(id) => id,
                None => {
                    tx.execute(
                        "INSERT INTO analysis_runs(message_id,provider,model,prompt_version,status,input_json,result_json) VALUES(?1,'local-rules','deterministic-rules',?2,'completed',?3,NULL)",
                        params![message_id, format!("doc-intel-{VERSION}"), serde_json::json!({"documentId": document_id}).to_string()],
                    ).map_err(|e| e.to_string())?;
                    tx.last_insert_rowid()
                }
            }
        };
        tx.execute(
            "INSERT INTO sales_requests(analysis_run_id,document_id,status,customer_name,external_number,requested_delivery_date) VALUES(?1,?2,'draft',?3,?4,?5)",
            params![run_id, document_id, customer_name, external_number, requested_delivery_date],
        ).map_err(|e| e.to_string())?;
        tx.last_insert_rowid()
    };
    let source_id = ensure_source(&tx, request_id, &message_id, extraction_id)?;

    let existing_items: Vec<DbItem> = {
        let mut stmt = tx.prepare(
            "SELECT id,ordinal,raw_description,name,article,manufacturer,quantity,unit,attributes_json,confidence FROM sales_request_items WHERE request_id=?1 ORDER BY ordinal",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([request_id], |r| Ok(DbItem {
            id: r.get(0)?, ordinal: r.get(1)?, raw_description: r.get(2)?, name: r.get(3)?, article: r.get(4)?,
            manufacturer: r.get(5)?, quantity: r.get(6)?, unit: r.get(7)?, attributes_json: r.get(8)?, confidence: r.get(9)?,
        })).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    let mut used: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
    let mut effective_items: Vec<DbItem> = Vec::new();
    let mut auto_evidence: BTreeMap<i64, Vec<EvidenceDraft>> = BTreeMap::new();
    let mut applied_override_ids: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
    for item in analysis.items.iter().take(MAX_ITEMS) {
        let existing_match = existing_items.iter().find(|e| e.ordinal == item.ordinal && !used.contains(&e.id));
        let mut values = DbItem {
            id: existing_match.map(|e| e.id).unwrap_or(0),
            ordinal: item.ordinal,
            raw_description: item.raw_description.clone(),
            name: item.name.clone(), article: item.article.clone(), manufacturer: item.manufacturer.clone(),
            quantity: item.quantity.clone(), unit: item.unit.clone(), attributes_json: item.attributes_json.clone(),
            confidence: item.confidence,
        };
        if values.id > 0 {
            if let Some((override_value, _)) = overrides.items.get(&values.id) {
                apply_item_override(&mut values, override_value);
                applied_override_ids.insert(values.id);
            }
        }
        if values.id == 0 {
            tx.execute(
                "INSERT INTO sales_request_items(request_id,ordinal,raw_description,name,article,manufacturer,quantity,unit,attributes_json,confidence) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![request_id, values.ordinal, values.raw_description, values.name, values.article, values.manufacturer, values.quantity, values.unit, values.attributes_json, values.confidence],
            ).map_err(|e| e.to_string())?;
            values.id = tx.last_insert_rowid();
        } else {
            tx.execute(
                "UPDATE sales_request_items SET ordinal=?2,raw_description=?3,name=?4,article=?5,manufacturer=?6,quantity=?7,unit=?8,attributes_json=?9,confidence=?10 WHERE id=?1",
                params![values.id, values.ordinal, values.raw_description, values.name, values.article, values.manufacturer, values.quantity, values.unit, values.attributes_json, values.confidence],
            ).map_err(|e| e.to_string())?;
        }
        used.insert(values.id);
        if !applied_override_ids.contains(&values.id) {
            auto_evidence.insert(values.id, item.evidence.clone());
        }
        effective_items.push(values);
    }
    // Preserve manually edited items that are no longer produced by automatic extraction.
    for (id, (override_value, _)) in &overrides.items {
        if used.contains(id) { continue; }
        let Some(existing) = existing_items.iter().find(|e| e.id == *id) else { continue; };
        let mut values = existing.clone();
        apply_item_override(&mut values, override_value);
        if effective_items.iter().any(|i| i.ordinal == values.ordinal) {
            values.ordinal = effective_items.iter().map(|i| i.ordinal).max().unwrap_or(0) + 1;
        }
        tx.execute(
            "UPDATE sales_request_items SET ordinal=?2,raw_description=?3,name=?4,article=?5,manufacturer=?6,quantity=?7,unit=?8,attributes_json=?9,confidence=?10 WHERE id=?1",
            params![values.id, values.ordinal, values.raw_description, values.name, values.article, values.manufacturer, values.quantity, values.unit, values.attributes_json, values.confidence],
        ).map_err(|e| e.to_string())?;
        used.insert(values.id);
        effective_items.push(values);
    }
    // Remove automatic items that disappeared; manual items are kept above.
    for existing in &existing_items {
        if used.contains(&existing.id) { continue; }
        tx.execute("DELETE FROM sales_item_evidence WHERE item_id=?1", [existing.id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM sales_request_items WHERE id=?1", [existing.id]).map_err(|e| e.to_string())?;
    }
    // Rebuild evidence: automatic provenance + manual correction rows.
    tx.execute("DELETE FROM sales_item_evidence WHERE item_id IN (SELECT id FROM sales_request_items WHERE request_id=?1)", [request_id]).map_err(|e| e.to_string())?;
    for item in &effective_items {
        if let Some(events) = auto_evidence.get(&item.id) {
            for ev in events {
                tx.execute(
                    "INSERT INTO sales_item_evidence(item_id,field,source_id,block_id,cell_id,excerpt) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![item.id, ev.field, source_id, ev.block_id, ev.cell_id, ev.excerpt],
                ).map_err(|e| e.to_string())?;
            }
        }
        if let Some((override_value, _)) = overrides.items.get(&item.id) {
            let fields = override_value.get("manualFields").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            if fields.is_empty() {
                tx.execute("INSERT INTO sales_item_evidence(item_id,field,source_id,block_id,cell_id,excerpt) VALUES(?1,'manual',?2,NULL,NULL,'Manual edit')", params![item.id, source_id]).map_err(|e| e.to_string())?;
            } else {
                for field in fields {
                    let name = field.as_str().unwrap_or("manual");
                    tx.execute("INSERT INTO sales_item_evidence(item_id,field,source_id,block_id,cell_id,excerpt) VALUES(?1,?2,?3,NULL,NULL,'Manual edit')", params![item.id, format!("manual:{name}"), source_id]).map_err(|e| e.to_string())?;
                }
            }
        }
    }
    write_revision(&tx, request_id, classification_id)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

fn apply_item_override(item: &mut DbItem, value: &serde_json::Value) {
    if !value.is_object() { return; }
    if let Some(v) = value.get("rawDescription").and_then(|v| v.as_str()) { item.raw_description = v.to_string(); }
    if value.get("name").is_some() { item.name = value.get("name").and_then(|v| v.as_str()).map(str::to_string); }
    if value.get("article").is_some() { item.article = value.get("article").and_then(|v| v.as_str()).map(str::to_string); }
    if value.get("manufacturer").is_some() { item.manufacturer = value.get("manufacturer").and_then(|v| v.as_str()).map(str::to_string); }
    if value.get("quantity").is_some() { item.quantity = value.get("quantity").and_then(|v| v.as_str()).map(str::to_string); }
    if value.get("unit").is_some() { item.unit = value.get("unit").and_then(|v| v.as_str()).map(str::to_string); }
    if let Some(attrs) = value.get("attributes") { item.attributes_json = attrs.to_string(); }
    if let Some(conf) = value.get("confidence").and_then(|v| v.as_f64()) { item.confidence = conf; }
}

pub(super) fn process_document(db: &mut Connection, document_id: i64) -> Result<bool, String> {
    let (blocks, cells, ocr, extraction_id) = load_sources(db, document_id)?;
    if blocks.is_empty() && cells.is_empty() && ocr.is_empty() { return Ok(false); }
    let analysis = analyze(&blocks, &cells, &ocr);
    save_analysis(db, document_id, extraction_id, &analysis, false)
}

pub(super) fn apply_manual_edit(db: &mut Connection, attachment_id: i64, edit: &DocumentEditInput) -> Result<serde_json::Value, String> {
    let document_id: Option<i64> = db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    let document_id = document_id.ok_or_else(|| "Document not found".to_string())?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let (classification_id, current_status, fields_json, extraction_id): (i64, String, String, Option<i64>) = tx
        .query_row("SELECT id,status,fields_json,extraction_id FROM document_classifications WHERE document_id=?1", [document_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional().map_err(|e| e.to_string())?
        .ok_or_else(|| "Document is not classified yet".to_string())?;
    let request_id: i64 = tx.query_row("SELECT id FROM sales_requests WHERE document_id=?1", [document_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?.ok_or_else(|| "Sales request not found".to_string())?;
    let message_id = message_for_document(&tx, document_id)?;
    let source_id = ensure_source(&tx, request_id, &message_id, extraction_id)?;
    let mut fields: Vec<FieldDraft> = serde_json::from_str(&fields_json).unwrap_or_default();
    let mut status = current_status.clone();
    let mut changed = false;
    if let Some(new_status) = edit.status.as_deref() {
        if !matches!(new_status, "auto" | "verified" | "rejected") { return Err("Invalid review status".into()); }
        if new_status != status {
            upsert_manual_edit(&tx, document_id, "classification", "status", &serde_json::to_string(new_status).map_err(|e| e.to_string())?, Some(&serde_json::to_string(&status).map_err(|e| e.to_string())?))?;
            status = new_status.to_string();
            changed = true;
        }
    }
    for field_edit in &edit.fields {
        let field = field_edit.field.trim();
        if !KNOWN_FIELDS.contains(&field) { return Err(format!("Unknown commercial field: {field}")); }
        let new_value: String = field_edit.value.trim().chars().take(MAX_FIELDS_CHARS).collect();
        let index = fields.iter().position(|f| f.field == field);
        let (old_value, was_manual, old_original) = match index {
            Some(i) => (fields[i].value.clone(), fields[i].manual, fields[i].original_value.clone()),
            None => (String::new(), false, None),
        };
        if new_value == old_value && index.is_some() { continue; }
        let original = if was_manual { old_original } else if index.is_some() { Some(old_value.clone()) } else { None };
        let original_json = original.as_ref().map(|v| serde_json::to_string(v).unwrap_or_else(|_| "\"\"".into()));
        upsert_manual_edit(&tx, document_id, "field", field, &serde_json::to_string(&new_value).map_err(|e| e.to_string())?, original_json.as_deref())?;
        let excerpt = format!("Manual edit: {}", new_value.chars().take(180).collect::<String>());
        if let Some(i) = index {
            fields[i].value = new_value.clone();
            fields[i].manual = true;
            fields[i].original_value = original;
            fields[i].excerpt = excerpt;
        } else {
            fields.push(FieldDraft { field: field.into(), value: new_value.clone(), block_id: None, cell_id: None, excerpt, manual: true, original_value: original });
        }
        if let Some(column) = core_field_column(field) {
            let value = if new_value.is_empty() { None } else { Some(new_value.clone()) };
            let sql = format!("UPDATE sales_requests SET {column}=?2 WHERE id=?1");
            tx.execute(&sql, params![request_id, value]).map_err(|e| e.to_string())?;
        }
        changed = true;
    }
    for item_edit in &edit.items {
        let existing: Option<DbItem> = tx.query_row(
            "SELECT id,ordinal,raw_description,name,article,manufacturer,quantity,unit,attributes_json,confidence FROM sales_request_items WHERE id=?1 AND request_id=?2",
            params![item_edit.id, request_id],
            |r| Ok(DbItem { id: r.get(0)?, ordinal: r.get(1)?, raw_description: r.get(2)?, name: r.get(3)?, article: r.get(4)?, manufacturer: r.get(5)?, quantity: r.get(6)?, unit: r.get(7)?, attributes_json: r.get(8)?, confidence: r.get(9)? }),
        ).optional().map_err(|e| e.to_string())?;
        let Some(existing) = existing else { return Err("Document item not found".into()); };
        let mut next = existing.clone();
        let mut fields_changed: Vec<String> = Vec::new();
        let apply_opt = |name: &str, value: &Option<String>, target: &mut Option<String>, changed_fields: &mut Vec<String>| -> Result<(), String> {
            if let Some(raw) = value {
                let cleaned: String = raw.trim().chars().take(300).collect();
                let updated = if cleaned.is_empty() { None } else { Some(cleaned) };
                if *target != updated { *target = updated; changed_fields.push(name.to_string()); }
            }
            Ok(())
        };
        apply_opt("name", &item_edit.name, &mut next.name, &mut fields_changed)?;
        apply_opt("article", &item_edit.article, &mut next.article, &mut fields_changed)?;
        apply_opt("manufacturer", &item_edit.manufacturer, &mut next.manufacturer, &mut fields_changed)?;
        apply_opt("quantity", &item_edit.quantity, &mut next.quantity, &mut fields_changed)?;
        apply_opt("unit", &item_edit.unit, &mut next.unit, &mut fields_changed)?;
        if let Some(attributes) = &item_edit.attributes {
            if !attributes.is_object() { return Err("Item attributes must be an object".into()); }
            let serialized = attributes.to_string();
            if next.attributes_json != serialized {
                next.attributes_json = serialized;
                fields_changed.push("attributes".into());
            }
        }
        if fields_changed.is_empty() { continue; }
        let existing_json = serde_json::json!({
            "ordinal": existing.ordinal, "rawDescription": existing.raw_description, "name": existing.name,
            "article": existing.article, "manufacturer": existing.manufacturer, "quantity": existing.quantity,
            "unit": existing.unit,
            "attributes": serde_json::from_str::<serde_json::Value>(&existing.attributes_json).unwrap_or_else(|_| serde_json::json!({})),
            "confidence": existing.confidence,
        }).to_string();
        let override_value = serde_json::json!({
            "ordinal": next.ordinal, "rawDescription": next.raw_description, "name": next.name,
            "article": next.article, "manufacturer": next.manufacturer, "quantity": next.quantity,
            "unit": next.unit,
            "attributes": serde_json::from_str::<serde_json::Value>(&next.attributes_json).unwrap_or_else(|_| serde_json::json!({})),
            "confidence": next.confidence, "manualFields": fields_changed,
        }).to_string();
        upsert_manual_edit(&tx, document_id, "item", &next.id.to_string(), &override_value, Some(&existing_json))?;
        tx.execute(
            "UPDATE sales_request_items SET name=?2,article=?3,manufacturer=?4,quantity=?5,unit=?6,attributes_json=?7 WHERE id=?1",
            params![next.id, next.name, next.article, next.manufacturer, next.quantity, next.unit, next.attributes_json],
        ).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM sales_item_evidence WHERE item_id=?1 AND field LIKE 'manual%'", [next.id]).map_err(|e| e.to_string())?;
        for field in &fields_changed {
            tx.execute(
                "INSERT INTO sales_item_evidence(item_id,field,source_id,block_id,cell_id,excerpt) VALUES(?1,?2,?3,NULL,NULL,?4)",
                params![next.id, format!("manual:{field}"), source_id, format!("Manual edit: {field}")],
            ).map_err(|e| e.to_string())?;
        }
        changed = true;
    }
    if changed && edit.status.is_none() && status == "auto" {
        upsert_manual_edit(&tx, document_id, "classification", "status", &serde_json::to_string("verified").map_err(|e| e.to_string())?, Some(&serde_json::to_string(&status).map_err(|e| e.to_string())?))?;
        status = "verified".into();
        changed = true;
    }
    if changed {
        tx.execute(
            "UPDATE document_classifications SET fields_json=?2,status=?3,updated_at=unixepoch() WHERE id=?1",
            params![classification_id, serde_json::to_string(&fields).map_err(|e| e.to_string())?, status],
        ).map_err(|e| e.to_string())?;
        write_revision(&tx, request_id, classification_id)?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    document_detail(db, attachment_id)
}

pub(super) fn reanalyze_document(db: &mut Connection, attachment_id: i64) -> Result<bool, String> {
    let document_id: Option<i64> = db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    let document_id = document_id.ok_or_else(|| "Document not found".to_string())?;
    let (blocks, cells, ocr, extraction_id) = load_sources(db, document_id)?;
    if blocks.is_empty() && cells.is_empty() && ocr.is_empty() { return Ok(false); }
    let analysis = analyze(&blocks, &cells, &ocr);
    save_analysis(db, document_id, extraction_id, &analysis, true)
}

// Text-only incoming demands use the same sales_requests/items/sources schema.
// Versioned processing_jobs records negative decisions too; reopening the UI
// never parses the archive again. No additional copy of the EML is stored.
pub(super) const MAIL_REQUEST_PROMPT: &str = "mail-request-v1";
const MAIL_REQUEST_JOB: &str = "mail-request";
pub(super) const MAIL_FOLLOWUP_PROMPT: &str = "mail-followup-v1";
const MAIL_REQUEST_JOB_VERSION: i64 = 3;
const MAX_MAIL_REQUEST_RAW: i64 = 2 * 1024 * 1024;
const MAX_MAIL_REQUEST_TEXT: usize = 32_000;

#[derive(Debug)]
struct MailRequestDraft {
    requirements: Vec<serde_json::Value>,
    items: Vec<ItemDraft>,
}

fn current_mail_text(text: &str) -> String {
    // Reuse the same quote segmentation as the mail viewer. A greeting
    // followed by a quoted old request must not generate a new request.
    let mut result = Vec::new();
    for segment in super::split_mail_text(text) {
        if segment.kind != "body" { break; }
        for line in segment.text.lines() {
            let lower = line.trim().to_lowercase();
            if ["с уважением", "с наилучшими пожеланиями", "best regards", "kind regards", "отправлено с"].iter().any(|prefix| lower.starts_with(*prefix)) {
                return result.join("\n");
            }
            result.push(line.to_string());
        }
    }
    result.join("\n")
}

fn analyze_mail_request(text: &str) -> Option<MailRequestDraft> {
    let current = current_mail_text(&text.chars().take(MAX_MAIL_REQUEST_TEXT).collect::<String>());
    let lower = current.to_lowercase().replace('ё', "е");
    let normalized = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    // Require explicit purchasing intent. Do not infer demand from a mere
    // product mention, a forwarded quotation, or a request for accounting papers.
    let markers = [
        ("invoice", &["прошу счет", "просим счет", "пришлите счет", "выставьте счет", "прошу выставить счет", "просим выставить счет", "направьте счет", "прошу выслать счет", "просим выслать счет", "можно счет", "нужен счет"][..]),
        ("price", &["прошу сообщить цену", "просим сообщить цену", "прошу цену", "просим цену", "сообщите цену", "подскажите цену", "уточните цену", "уточнить цену", "сообщить стоимость", "уточнить стоимость", "уточните стоимость", "сообщите стоимость", "прошу стоимость", "просим стоимость", "подскажите стоимость", "интересует цена", "интересует стоимость", "прошу кп", "просим кп", "пришлите кп", "предоставить кп", "прошу коммерческое предложение", "просим коммерческое предложение"][..]),
        ("availability", &["прошу сообщить наличие", "просим сообщить наличие", "уточнить наличие", "подскажите наличие", "есть ли в наличии", "интересует наличие", "прошу наличие"][..]),
        ("supply", &["просим поставить", "прошу поставить", "просим подобрать", "прошу подобрать", "просим рассмотреть возможность поставки"][..]),
    ];
    // These are accounting requests, not new demands. Avoid false positives
    // from substrings such as "прошу счет-фактуру".
    if ["счет-фактур", "счет фактур", "счет не нужен", "не нужен счет", "не выставляйте счет", "не нужно выставлять счет", "отмените счет", "прошу отменить счет"].iter().any(|x| normalized.contains(*x)) {
        return None;
    }
    let mut requirements = Vec::new();
    for (kind, phrases) in markers {
        if phrases.iter().any(|phrase| normalized.contains(*phrase)) {
            requirements.push(serde_json::json!({"kind":kind}));
        }
    }
    if requirements.is_empty() { return None; }
    for (kind, needles) in [
        ("delivery_time", &["срок поставки", "срок изготовления", "срок отгрузки", "сроки поставки", "стоимость и срок", "цену и срок", "стоимость, срок", "цену, срок"][..]),
        ("photo", &["фотограф", "фото"][..]),
        ("passport", &["паспорт"][..]),
        ("certificate", &["сертификат"][..]),
    ] {
        if needles.iter().any(|needle| normalized.contains(*needle)) {
            requirements.push(serde_json::json!({"kind":kind}));
        }
    }

    // Only conservative item lines: an explicit terminal count and piece/set
    // unit, a nonempty name, no price/date/requisites. Reuse the document
    // item parser for these lines and keep mail provenance (no fake block ID).
    let mut items = Vec::new();
    for line in current.lines().take(250) {
        let line = line.trim();
        if line.len() > 500 { continue; }
        let lower_line = line.to_lowercase();
        if ["тел.", "телефон", "инн", "кпп", "адрес", "грузополучатель", "срок", "оплата", "доставка", "фото", "паспорт", "сертификат", "цена", "стоимость", "итого", "всего"].iter().any(|prefix| lower_line.starts_with(*prefix))
            || lower_line.contains("цена") || lower_line.contains("руб.") || lower_line.contains("₽") {
            continue;
        }
        let mut item_line = line;
        if let Some((prefix, tail)) = line.split_once(':') {
            let p = prefix.to_lowercase();
            if ["прошу", "просим", "выставьте", "пришлите", "поставить", "необходимо", "требуется", "позиции", "перечень"].iter().any(|x| p.contains(*x)) {
                item_line = tail.trim();
            }
        }
        // Strip a known request prefix without changing the product model.
        let lower_item = item_line.to_lowercase();
        let lower_item_normalized = lower_item.replace('ё', "е");
        for prefix in ["прошу выставить счет на ", "просим выставить счет на ", "прошу счет на ", "просим счет на ", "выставьте счет на ", "пришлите счет на ", "нужен счет на ", "прошу поставить ", "просим поставить "] {
            if lower_item_normalized.starts_with(prefix) {
                // Character offsets, not bytes: ё/е and case changes must
                // not produce an invalid UTF-8 slice.
                let offset = item_line.char_indices().nth(prefix.chars().count()).map(|(i,_)|i).unwrap_or(item_line.len());
                item_line = item_line[offset..].trim();
                break;
            }
        }
        let words: Vec<&str> = item_line.split_whitespace().collect();
        if words.len() < 3 { continue; }
        // Accept both "10 шт." and the common table column order "шт. 10".
        let clean_unit = |word: &str| word.trim_matches(|c: char| matches!(c,'.'|','|';'|')')).to_lowercase();
        let is_piece = |word:&str| matches!(clean_unit(word).as_str(),"шт"|"компл"|"комплект"|"ед");
        let last=words[words.len()-1];
        let penultimate=words[words.len()-2];
        let (qty_token,unit_token,reverse)=if is_piece(last){(penultimate,last,false)}
            else if is_piece(penultimate){(last,penultimate,true)}
            else{continue;};
        let qty=qty_token.trim_matches(|c:char|matches!(c,'('|')'|';'));
        if qty.is_empty() || qty.len()>12 || !qty.chars().all(|c|c.is_ascii_digit()||c==','||c=='.')
            || qty.replace(',',".").parse::<f64>().ok().is_none_or(|n|!n.is_finite()||n<=0.0){continue;}
        let parser_line=if reverse{
            format!("{} {} {}",words[..words.len()-2].join(" "),qty,unit_token)
        }else{item_line.to_string()};
        let mut parsed=parse_items_from_blocks(&[BlockRef{id:0,text:parser_line,locator:"mail".into()}]);
        for mut item in parsed.drain(..){
            // Do not mistake an earlier dimension/model number for quantity.
            if item.quantity.as_deref()!=Some(qty)||item.unit.as_deref().is_none_or(|u|clean_unit(u)!=clean_unit(unit_token)){continue;}
            item.raw_description=clip(item_line,500);
            for evidence in &mut item.evidence{evidence.excerpt=clip(item_line,240);}
            items.push(item);
        }
        if items.len()>=MAX_ITEMS{break;}
    }
    for (index, item) in items.iter_mut().enumerate() {
        item.ordinal = (index+1) as i64;
        if let Some(name) = item.name.as_mut() {
            *name = name.trim_end_matches(|c: char| c.is_whitespace() || matches!(c,'-'|'–'|'—')).to_string();
        }
        for evidence in &mut item.evidence { evidence.block_id = None; }
    }
    Some(MailRequestDraft { requirements, items })
}

// Deliberately conservative HTML-to-text conversion for mail analysis only.
// No browser, script execution or network requests. Stop at quote containers;
// do not flatten previous messages into the current request.
fn mail_html_text(html: &str) -> Option<String> {
    fn decode(text: &str, output: &mut String) {
        let mut rest = text;
        while let Some(i) = rest.find('&') {
            output.push_str(&rest[..i]);
            rest = &rest[i+1..];
            let Some(end) = rest.find(';').filter(|end| *end <= 16) else {
                output.push('&');
                continue;
            };
            let entity = &rest[..end];
            let ch = match entity {
                "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'),
                "quot" => Some('"'), "apos" => Some('\''), "nbsp" => Some(' '),
                "ndash" => Some('–'), "mdash" => Some('—'), "bull" => Some('•'),
                _ => entity.strip_prefix("#x").or_else(||entity.strip_prefix("#X"))
                    .and_then(|v|u32::from_str_radix(v,16).ok())
                    .or_else(||entity.strip_prefix('#').and_then(|v|v.parse::<u32>().ok()))
                    .and_then(char::from_u32),
            };
            if let Some(ch) = ch {
                output.push(if ch == '\u{a0}' { ' ' } else { ch });
                rest = &rest[end+1..];
            } else {
                output.push('&');
            }
        }
        output.push_str(rest);
    }
    let lower = html.to_ascii_lowercase();
    let mut pos = 0;
    let mut output = String::new();
    while pos < html.len() {
        let Some(rel) = html[pos..].find('<') else {
            decode(&html[pos..], &mut output);
            break;
        };
        let start = pos + rel;
        decode(&html[pos..start], &mut output);
        if lower[start..].starts_with("<!--") {
            let end = lower[start+4..].find("-->")?;
            pos = start+4+end+3;
            continue;
        }
        let mut quote = None;
        let mut end = None;
        for (i,ch) in html[start+1..].char_indices() {
            if let Some(q) = quote { if ch == q { quote = None; } }
            else if ch == '"' || ch == '\'' { quote = Some(ch); }
            else if ch == '>' { end = Some(start+1+i); break; }
        }
        let end = end?;
        let tag = lower[start+1..end].trim();
        let name = tag.trim_start_matches('/').split(|c:char| c.is_ascii_whitespace() || c=='/').next().unwrap_or("");
        pos = end+1;
        if !tag.starts_with('/') && (name == "blockquote" ||
            ["gmail_quote","gmail_extra","yahoo_quoted","divrplyfwdmsg","moz-cite-prefix","moz-forward-container","outlookmessageheader","isforwardcontent","gmail_signature","moz-signature"].iter().any(|marker|tag.contains(*marker))) {
            break;
        }
        if !tag.starts_with('/') && ["head","script","style","title","template"].contains(&name) {
            let close = format!("</{name}");
            let close_start = pos + lower[pos..].find(&close)?;
            pos = close_start + lower[close_start..].find('>')? + 1;
            continue;
        }
        // Hidden/ambiguous content is not reliable evidence of a current request.
        let compact: String = tag.chars().filter(|c|!c.is_ascii_whitespace()).collect();
        if compact.contains("display:none") || compact.contains("visibility:hidden") || compact.contains("mso-hide:all") || tag.split_ascii_whitespace().any(|a|a=="hidden" || a.starts_with("hidden=")) || compact.contains("aria-hidden=\"true\"") || compact.contains("aria-hidden='true'") {
            break;
        }
        if ["br","p","div","tr","li","hr","section"].contains(&name) { output.push('\n'); }
        else if ["td","th"].contains(&name) { output.push(' '); }
        if output.len() > MAX_MAIL_REQUEST_TEXT * 4 { break; }
    }
    Some(output)
}

fn mail_request_text_part(part: &mailparse::ParsedMail<'_>, mime: &str) -> Option<String> {
    let disposition = part.get_content_disposition();
    if disposition.disposition == mailparse::DispositionType::Attachment || disposition.params.contains_key("filename")
        || part.ctype.params.contains_key("name") || part.ctype.mimetype.eq_ignore_ascii_case("message/rfc822") {
        return None;
    }
    if part.ctype.mimetype.eq_ignore_ascii_case(mime) { return part.get_body().ok(); }
    part.subparts.iter().find_map(|p|mail_request_text_part(p,mime))
}

fn mail_request_body(part: &mailparse::ParsedMail<'_>) -> Option<String> {
    if let Some(plain) = mail_request_text_part(part,"text/plain").filter(|s|!s.trim().is_empty()) {
        return Some(plain);
    }
    mail_html_text(&mail_request_text_part(part,"text/html")?)
}

fn analyze_mail_followup(text: &str) -> Vec<serde_json::Value> {
    let current = current_mail_text(&text.chars().take(MAX_MAIL_REQUEST_TEXT).collect::<String>());
    // Do not turn a new commercial demand or a changed equipment list into
    // an ancillary requirement of an older purchase.
    if analyze_mail_request(&current).is_some() || current.chars().any(|c|c.is_ascii_digit()) { return Vec::new(); }
    let normalized = current.to_lowercase().replace('ё',"е");
    let normalized = normalized.split(|c:char|!c.is_alphabetic()).filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" ");
    if ["не нужно","не надо","не требуется","не присылайте","не отправляйте","не нужен","не нужна","не нужны","не интересует","отмените","вместо","другой","другая","заменить"].iter().any(|p|normalized.contains(*p)) {
        return Vec::new();
    }
    let mut requirements = Vec::new();
    for (kind, phrases) in [
        ("photo",&["пришлите фото","пришлите фотографию","отправьте фото","отправьте фотографию","еще фото пожалуйста","фото пожалуйста","можно фото","можно фотографию","прошу фото","просим фото"][..]),
        ("passport",&["пришлите паспорт","отправьте паспорт","паспорт пожалуйста","можно паспорт","прошу паспорт","просим паспорт"][..]),
        ("certificate",&["пришлите сертификат","отправьте сертификат","сертификат пожалуйста","можно сертификат","прошу сертификат","просим сертификат"][..]),
        ("delivery_time",&["подскажите срок поставки","уточните срок поставки","сообщите срок поставки","подскажите срок изготовления","уточните срок изготовления","какой срок поставки","какие сроки поставки"][..]),
    ] {
        if let Some(phrase)=phrases.iter().find(|p|normalized.contains(**p)) {
            requirements.push(serde_json::json!({"kind":kind,"excerpt":phrase}));
        }
    }
    requirements
}

enum MailDemand {
    Request(MailRequestDraft),
    Followup(serde_json::Value),
}

fn classify_mail_request(account: &str, raw: &[u8]) -> Option<MailDemand> {
    use mailparse::MailHeaderMap;
    let key: serde_json::Value = serde_json::from_str(account).ok()?;
    let login = key.get(2)?.as_str()?;
    let mail = mailparse::parse_mail(raw).ok()?;
    let from = mail.headers.get_first_value("From")?;
    let senders = super::parse_participant_addresses(&from);
    if senders.len() != 1 || senders[0].eq_ignore_ascii_case(login) || senders[0].is_empty() { return None; }
    let sender = senders[0].to_lowercase();
    if ["no-reply", "noreply", "mailer-daemon", "postmaster"].iter().any(|s|sender.contains(*s)) { return None; }
    if mail.headers.get_first_value("Auto-Submitted").is_some_and(|v| !v.trim().eq_ignore_ascii_case("no"))
        || mail.headers.get_first_value("List-Id").is_some()
        || mail.headers.get_first_value("Precedence").is_some_and(|v| matches!(v.trim().to_lowercase().as_str(),"bulk"|"list"|"junk")) {
        return None;
    }
    let subject = mail.headers.get_first_value("Subject").unwrap_or_default().trim().to_lowercase();
    if ["fw:", "fwd:", "пересылка:"].iter().any(|p|subject.starts_with(*p)) { return None; }
    let explicit = mail.headers.get_all_values("In-Reply-To").join(" ");
    let references = mail.headers.get_all_values("References").join(" ");
    let body = mail_request_body(&mail)?;
    if !explicit.trim().is_empty() || !references.trim().is_empty() {
        let parent = crate::control::reply_parent(&explicit,&references)?;
        let requirements = analyze_mail_followup(&body);
        if requirements.is_empty() { return None; }
        return Some(MailDemand::Followup(serde_json::json!({"kind":"followup","parentHeader":parent,"sender":sender,"requirements":requirements})));
    }
    if ["re:", "ответ:"].iter().any(|p|subject.starts_with(*p)) { return None; }
    analyze_mail_request(&body).map(MailDemand::Request)
}

pub(super) fn process_mail_requests(db: &mut Connection) -> Result<usize, String> {
    if super::mail_sync::background_yield() { return Ok(0); }
    // Reuse completed MIME work and the existing folder opt-in. Exclude real
    // attachments; inline signatures must not exclude an ordinary text request.
    let ids: Vec<(String, String, bool)> = {
        let mut stmt = db.prepare(
            "SELECT j.message_id,m.account,
                length(m.raw)<=?1 AND NOT EXISTS(
                  SELECT 1 FROM attachments a WHERE a.message_id=j.message_id
                    AND NOT EXISTS(SELECT 1 FROM mail_mime_display_index i JOIN json_each(i.inline_image_paths) p WHERE i.message_id=a.message_id AND p.value=a.part_path)
                ) AND NOT EXISTS(
                  SELECT 1 FROM sales_request_sources s JOIN sales_requests r ON r.id=s.request_id
                  WHERE s.message_id=j.message_id AND r.document_id IS NOT NULL
                )
             FROM processing_jobs j JOIN mail_messages m ON m.id=j.message_id
             WHERE j.kind='mime' AND j.version=1 AND j.status='completed'
               AND EXISTS(SELECT 1 FROM mail_locations l JOIN settings s ON s.key='processing-folders'
                   JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder
                   WHERE l.message_id=j.message_id AND coalesce(json_extract(f.value,'$.mode'),'process')='process')
               AND NOT EXISTS(SELECT 1 FROM processing_jobs p WHERE p.message_id=j.message_id AND p.kind=?2 AND p.version=?3)
               AND NOT EXISTS(SELECT 1 FROM analysis_runs ar WHERE ar.message_id=j.message_id AND ar.provider='local-rules' AND ar.prompt_version IN (?4,?5) AND ar.status='completed')
             ORDER BY j.id DESC LIMIT 10"
        ).map_err(|e|e.to_string())?;
        let rows = stmt.query_map(params![MAX_MAIL_REQUEST_RAW, MAIL_REQUEST_JOB, MAIL_REQUEST_JOB_VERSION, MAIL_REQUEST_PROMPT, MAIL_FOLLOWUP_PROMPT], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|e|e.to_string())?;
        rows.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?
    };
    let mut processed = 0;
    for (id, account, eligible) in ids {
        if super::mail_sync::background_yield() { break; }
        let draft = if eligible {
            let raw: Vec<u8> = db.query_row("SELECT raw FROM mail_messages WHERE id=?1", [&id], |r|r.get(0)).map_err(|e|e.to_string())?;
            classify_mail_request(&account, &raw)
        } else { None };
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e|e.to_string())?;
        let claimed = tx.execute("INSERT OR IGNORE INTO processing_jobs(message_id,kind,version,status,attempts) VALUES(?1,?2,?3,'completed',1)", params![id, MAIL_REQUEST_JOB, MAIL_REQUEST_JOB_VERSION]).map_err(|e|e.to_string())?;
        if claimed == 0 { continue; }
        // Version-1 positive decisions and existing followup results are
        // immutable here; recheck inside the writer transaction as well.
        let already_exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM analysis_runs WHERE message_id=?1 AND provider='local-rules' AND prompt_version IN (?2,?3) AND status='completed')",params![id,MAIL_REQUEST_PROMPT,MAIL_FOLLOWUP_PROMPT],|r|r.get(0)).map_err(|e|e.to_string())?;
        if already_exists { tx.commit().map_err(|e|e.to_string())?; continue; }
        match draft {
        Some(MailDemand::Request(draft)) => {
            let result = serde_json::json!({"kind":"request","requirements":draft.requirements}).to_string();
            tx.execute("INSERT INTO analysis_runs(message_id,provider,model,prompt_version,status,result_json) VALUES(?1,'local-rules','deterministic-rules',?2,'completed',?3)", params![id,MAIL_REQUEST_PROMPT,result]).map_err(|e|e.to_string())?;
            let run = tx.last_insert_rowid();
            tx.execute("INSERT INTO sales_requests(analysis_run_id,status) VALUES(?1,'draft')",[run]).map_err(|e|e.to_string())?;
            let request = tx.last_insert_rowid();
            tx.execute("INSERT INTO sales_request_sources(request_id,message_id) VALUES(?1,?2)",params![request,id]).map_err(|e|e.to_string())?;
            let source = tx.last_insert_rowid();
            for item in draft.items {
                tx.execute("INSERT INTO sales_request_items(request_id,ordinal,raw_description,name,article,manufacturer,quantity,unit,attributes_json,confidence) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",params![request,item.ordinal,item.raw_description,item.name,item.article,item.manufacturer,item.quantity,item.unit,item.attributes_json,item.confidence]).map_err(|e|e.to_string())?;
                let item_id=tx.last_insert_rowid();
                for ev in item.evidence {
                    tx.execute("INSERT INTO sales_item_evidence(item_id,field,source_id,excerpt) VALUES(?1,?2,?3,?4)",params![item_id,ev.field,source,ev.excerpt]).map_err(|e|e.to_string())?;
                }
            }
            processed += 1;
        }
        Some(MailDemand::Followup(event)) => {
            tx.execute("INSERT INTO analysis_runs(message_id,provider,model,prompt_version,status,result_json) VALUES(?1,'local-rules','deterministic-rules',?2,'completed',?3)",params![id,MAIL_FOLLOWUP_PROMPT,event.to_string()]).map_err(|e|e.to_string())?;
            processed += 1;
        }
        None => {}
        }
        tx.commit().map_err(|e|e.to_string())?;
    }
    Ok(processed)
}

pub(super) fn process_selected(db: &mut Connection) -> Result<usize, String> {
    if super::mail_sync::background_yield() { return Ok(0); }
    let ids: Vec<i64> = {
        let mut stmt = db.prepare(
            "SELECT d.id FROM documents d JOIN attachments a ON a.id=d.attachment_id JOIN mail_locations l ON l.message_id=a.message_id
             LEFT JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid
             JOIN settings s ON s.key='processing-folders'
             JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder
             WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process'
               AND (EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.status='completed')
                    OR EXISTS(SELECT 1 FROM ocr_runs r WHERE r.document_id=d.id AND r.status='completed'))
               AND NOT EXISTS(SELECT 1 FROM document_classifications c WHERE c.document_id=d.id AND c.version=?1)
             ORDER BY coalesce(lm.date_utc,0) DESC,d.id LIMIT 2",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([VERSION], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    let mut processed = 0;
    for id in ids {
        if super::mail_sync::background_yield() { break; }
        if process_document(db, id)? { processed += 1; }
    }
    Ok(processed)
}

pub(super) fn document_detail(db: &Connection, attachment_id: i64) -> Result<serde_json::Value, String> {
    let document_id: Option<i64> = db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    let Some(document_id) = document_id else { return Ok(serde_json::json!({"documentId":null,"classification":null,"request":null})); };
    let class: Option<String> = db.query_row(
        "SELECT json_object('id',c.id,'kind',c.kind,'confidence',c.confidence,'status',c.status,'reasons',json(c.reasons_json),'fields',json(c.fields_json),'extractionId',c.extraction_id,'updatedAt',c.updated_at) FROM document_classifications c WHERE c.document_id=?1",
        [document_id], |r| r.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let request: Option<i64> = db.query_row("SELECT id FROM sales_requests WHERE document_id=?1", [document_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    if let Some(request_id) = request {
        let mut stmt = db.prepare(
            "SELECT i.id,i.ordinal,i.raw_description,i.name,i.article,i.manufacturer,i.quantity,i.unit,i.attributes_json,i.confidence,
                    (SELECT json_group_array(json_object('field',e.field,'blockId',e.block_id,'cellId',e.cell_id,'excerpt',e.excerpt)) FROM sales_item_evidence e WHERE e.item_id=i.id)
             FROM sales_request_items i WHERE i.request_id=?1 ORDER BY i.ordinal LIMIT ?2",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![request_id, MAX_ITEMS as i64], |r| {
            let evidence: String = r.get(10)?;
            Ok(serde_json::json!({
                "id": r.get::<_,i64>(0)?, "ordinal": r.get::<_,i64>(1)?, "rawDescription": r.get::<_,String>(2)?,
                "name": r.get::<_,Option<String>>(3)?, "article": r.get::<_,Option<String>>(4)?,
                "manufacturer": r.get::<_,Option<String>>(5)?, "quantity": r.get::<_,Option<String>>(6)?,
                "unit": r.get::<_,Option<String>>(7)?,
                "attributes": serde_json::from_str::<serde_json::Value>(&r.get::<_,String>(8)?).unwrap_or(serde_json::json!({})),
                "confidence": r.get::<_,f64>(9)?,
                "evidence": serde_json::from_str::<serde_json::Value>(&evidence).unwrap_or_else(|_| serde_json::json!([])),
            }))
        }).map_err(|e| e.to_string())?;
        for row in rows { items.push(row.map_err(|e| e.to_string())?); }
    }
    let mut revisions = Vec::new();
    if let Some(request_id) = request {
        let mut stmt = db.prepare(
            "SELECT id,snapshot_json,created_at FROM sales_request_revisions WHERE request_id=?1 ORDER BY id DESC LIMIT 20",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map([request_id], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,i64>(2)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (id, raw, created_at) = row.map_err(|e| e.to_string())?;
            let snapshot: serde_json::Value = serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({}));
            let kind = snapshot.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let status = snapshot.get("status").and_then(|v| v.as_str()).unwrap_or("");
            let customer = snapshot.get("customerName").and_then(|v| v.as_str()).unwrap_or("");
            let number = snapshot.get("externalNumber").and_then(|v| v.as_str()).unwrap_or("");
            let items_count = snapshot.get("items").and_then(|v| v.as_array()).map(|v| v.len()).unwrap_or(0);
            revisions.push(serde_json::json!({
                "id": id, "createdAt": created_at, "kind": kind, "status": status,
                "customerName": customer, "externalNumber": number, "itemsCount": items_count,
            }));
        }
    }
    Ok(serde_json::json!({"documentId": document_id, "classification": class.map(|s| serde_json::from_str::<serde_json::Value>(&s).unwrap_or(serde_json::Value::Null)), "items": items, "revisions": revisions}))
}

#[tauri::command(async)]
pub(super) fn document_intel_get(attachment_id: i64, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    document_detail(&db, attachment_id)
}

#[tauri::command(async)]
pub(super) fn document_intel_review(attachment_id: i64, edit: DocumentEditInput, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let mut db = super::open_cache(&super::cache_path(&app_handle)?)?;
    apply_manual_edit(&mut db, attachment_id, &edit)
}

#[tauri::command(async)]
pub(super) fn document_intel_reanalyze(attachment_id: i64, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let mut db = super::open_cache(&super::cache_path(&app_handle)?)?;
    reanalyze_document(&mut db, attachment_id)?;
    document_detail(&db, attachment_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_with_doc(filename: &str, content: &[u8]) -> (Connection, i64) {
        let db = super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"process"}]).to_string()]).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1','a',x'00')", []).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES('a','INBOX',1,1,'m1')", []).unwrap();
        db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m1','1',?1,'application/pdf',?2)", params![filename, content]).unwrap();
        let attachment: i64 = db.query_row("SELECT id FROM attachments WHERE message_id='m1'", [], |r| r.get(0)).unwrap();
        let document: i64 = db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment], |r| r.get(0)).unwrap();
        (db, document)
    }

    fn add_extraction(db: &Connection, document: i64, text: &str) -> i64 {
        db.execute("INSERT INTO document_extractions(document_id,extractor,version,status) VALUES(?1,'pdf','7','completed')", [document]).unwrap();
        let extraction = db.last_insert_rowid();
        for (ordinal, page) in text.split('\u{000c}').enumerate() {
            let kind = if page.trim().is_empty() { "ocr-required" } else { "page" };
            db.execute("INSERT INTO document_blocks(extraction_id,ordinal,kind,text,locator_json) VALUES(?1,?2,?3,?4,?5)",
                params![extraction, ordinal as i64, kind, page, serde_json::json!({"page": ordinal + 1}).to_string()]).unwrap();
        }
        extraction
    }

    #[test]
    fn html_requests_ignore_quotes_and_decode_visible_items() {
        let html = "<html><head><style>.x {display:none}</style></head><body><p>Прошу выставить счёт на:</p><table><tr><td>ККТ-61А</td><td>1&nbsp;шт.</td></tr></table><blockquote>ТЭ-50 99 шт.</blockquote></body></html>";
        let text = mail_html_text(html).unwrap();
        let request = analyze_mail_request(&text).unwrap();
        assert_eq!(request.items.len(),1);
        assert_eq!(request.items[0].name.as_deref(),Some("ККТ-61А"));
        assert_eq!(request.items[0].quantity.as_deref(),Some("1"));
        assert!(analyze_mail_request(&mail_html_text("<div>Спасибо!</div><div class='gmail_quote'>Прошу счёт на ТЭ-50 4 шт.</div>").unwrap()).is_none());
        assert!(analyze_mail_request(&mail_html_text("<p>Здравствуйте</p><div style='display: none'>Прошу счёт на ТЭ-50</div>").unwrap()).is_none());
        assert!(mail_html_text("<div title='unfinished>").is_none());
    }

    #[test]
    fn equivalent_price_requests_recognize_both_quantity_orders() {
        let first = analyze_mail_request("Добрый день!\nПрошу сообщить стоимость и срок поставки:\nКонтактор 160А AC380 КТ-6023 10 шт.").unwrap();
        let html = "<p>Добрый день!</p><p>Прошу уточнить стоимость и срок:</p><table><tr><td>Блок сил. резистор. БСР-30У5; марка: БСР-30У5</td><td>шт.</td><td>1</td></tr></table><p>Спасибо!</p>";
        let second = analyze_mail_request(&mail_html_text(html).unwrap()).unwrap();
        for draft in [&first,&second] {
            assert!(draft.requirements.iter().any(|r|r["kind"]=="price"));
            assert!(draft.requirements.iter().any(|r|r["kind"]=="delivery_time"));
            assert_eq!(draft.items.len(),1);
        }
        assert_eq!(first.items[0].quantity.as_deref(),Some("10"));
        assert_eq!(second.items[0].quantity.as_deref(),Some("1"));
        assert!(second.items[0].name.as_deref().unwrap().contains("БСР-30У5"));
        assert!(second.items[0].raw_description.ends_with("шт.  1") || second.items[0].raw_description.split_whitespace().collect::<Vec<_>>().ends_with(&["шт.","1"]));
        assert!(analyze_mail_request("Спасибо!\n> Прошу уточнить стоимость и срок").is_none());
    }

    #[test]
    fn followups_are_explicit_and_do_not_create_new_requests() {
        let result=analyze_mail_followup("Спасибо! Ещё фото, пожалуйста.\n> Прошу счёт на ТЭ-50 4 шт.");
        assert_eq!(result.len(),1);
        assert_eq!(result[0]["kind"],"photo");
        assert!(analyze_mail_followup("Спасибо!\n> Пришлите фото").is_empty());
        assert!(analyze_mail_followup("Не нужно, пришлите фото позже").is_empty());
        assert!(analyze_mail_followup("Прошу счёт на ТЭ-50 и пришлите фото").is_empty());
        assert!(analyze_mail_followup("Пришлите фото ККТ-61А").is_empty());
    }

    #[test]
    fn newer_rules_backfill_negative_jobs_without_duplicating_existing_demands() {
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        let account=serde_json::json!(["imap.example.test",993,"sales@example.test"]).to_string();
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)",[serde_json::json!([{"account":account,"folder":"INBOX","mode":"process"}]).to_string()]).unwrap();
        for (uid,id,extra,mime,body) in [
            (1,"old-positive","","text/plain","Прошу счет на ТЭ-50 — 4 шт."),
            (2,"old-html","","text/html","<p>Прошу уточнить стоимость и срок:</p><table><tr><td>Блок резисторов БСР-30У5</td><td>шт.</td><td>1</td></tr></table>"),
            (3,"old-followup","In-Reply-To: <answer@example.test>\r\n","text/html","<div>Ещё фото, пожалуйста.</div><blockquote>Старое письмо</blockquote>"),
        ] {
            let raw=format!("From: client@example.test\r\nTo: sales@example.test\r\nSubject: request\r\n{extra}Content-Type: {mime}; charset=utf-8\r\n\r\n{body}").into_bytes();
            db.execute("INSERT INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)",params![id,account,raw]).unwrap();
            db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',1,?2,?3)",params![account,uid,id]).unwrap();
            db.execute("INSERT INTO processing_jobs(message_id,kind,version,status) VALUES(?1,'mime',1,'completed'),(?1,'mail-request',2,'completed')",[id]).unwrap();
        }
        db.execute("INSERT INTO analysis_runs(message_id,provider,model,prompt_version,status,result_json) VALUES('old-positive','local-rules','deterministic-rules',?1,'completed','{\"kind\":\"request\",\"requirements\":[{\"kind\":\"invoice\"}]}')",[MAIL_REQUEST_PROMPT]).unwrap();
        let run=db.last_insert_rowid();
        db.execute("INSERT INTO sales_requests(analysis_run_id,status) VALUES(?1,'draft')",[run]).unwrap();
        let request=db.last_insert_rowid();
        db.execute("INSERT INTO sales_request_sources(request_id,message_id) VALUES(?1,'old-positive')",[request]).unwrap();
        assert_eq!(process_mail_requests(&mut db).unwrap(),2);
        assert_eq!(process_mail_requests(&mut db).unwrap(),0);
        let count:i64=db.query_row("SELECT count(*) FROM sales_requests",[],|r|r.get(0)).unwrap();
        assert_eq!(count,2);
        let event:String=db.query_row("SELECT result_json FROM analysis_runs WHERE message_id='old-followup' AND prompt_version=?1",[MAIL_FOLLOWUP_PROMPT],|r|r.get(0)).unwrap();
        let event:serde_json::Value=serde_json::from_str(&event).unwrap();
        assert_eq!(event["parentHeader"],"answer@example.test");
        assert_eq!(event["requirements"][0]["kind"],"photo");
        let jobs:i64=db.query_row("SELECT count(*) FROM processing_jobs WHERE kind='mail-request' AND version=3",[],|r|r.get(0)).unwrap();
        assert_eq!(jobs,2);
    }

    #[test]
    fn text_request_extracts_explicit_items_and_ignores_quoted_or_signature_text() {
        let text = "Добрый день!\nПрошу выставить счёт на:\nГидротолкатель ТЭ-50 — 4 шт.\nКомандоконтроллер ККТ-61А — 1 шт.\nПодскажите срок поставки и пришлите фото.\nС уважением, менеджер\nТормоз ТКГ-400 — 99 шт.\n> Просим счёт на старый товар";
        let result=analyze_mail_request(text).unwrap();
        assert_eq!(result.items.len(),2);
        assert_eq!(result.items[0].name.as_deref(),Some("Гидротолкатель ТЭ-50"));
        assert_eq!(result.items[1].name.as_deref(),Some("Командоконтроллер ККТ-61А"));
        assert_eq!(result.items[1].quantity.as_deref(),Some("1"));
        assert!(result.requirements.iter().any(|r|r["kind"]=="photo"));
        assert!(result.requirements.iter().any(|r|r["kind"]=="delivery_time"));
        assert!(result.items.iter().flat_map(|i|&i.evidence).all(|e|e.block_id.is_none()));
        assert!(analyze_mail_request("Спасибо!\n> Прошу выставить счет на ТЭ-50 — 4 шт.").is_none());
        assert!(analyze_mail_request("Пришлите счет-фактуру.").is_none());
        assert!(analyze_mail_request("Коммерческое предложение на наши товары.").is_none());
        assert!(analyze_mail_request("Подскажите, есть ли оплата?").is_none());
        assert!(analyze_mail_request("Прошу выставить счет на тормоза.").unwrap().items.is_empty());
    }

    #[test]
    fn mail_request_worker_is_idempotent_and_respects_processing_folders() {
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        let account=serde_json::json!(["imap.example.test",993,"sales@example.test"]).to_string();
        let folders=serde_json::json!([{"account":account,"folder":"INBOX","mode":"process"},{"account":account,"folder":"Store","mode":"store"}]).to_string();
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)",[folders]).unwrap();
        for (uid,id,folder,sender,extra,body) in [
            (1,"text-demand","INBOX","client@example.test","","Прошу выставить счет на:\nККТ-61А — 1 шт."),
            (2,"store-demand","Store","client@example.test","","Прошу выставить счет на:\nТЭ-50 — 4 шт."),
            (3,"own-message","INBOX","sales@example.test","","Прошу выставить счет на ТЭ-50"),
            (4,"quoted-reply","INBOX","client@example.test","In-Reply-To: <old@example.test>\r\n","Спасибо!\n> Прошу выставить счет на ТЭ-50"),
        ] {
            let raw=format!("From: {sender}\r\nTo: sales@example.test\r\nSubject: request\r\n{extra}Content-Type: text/plain; charset=utf-8\r\n\r\n{body}").into_bytes();
            db.execute("INSERT INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)",params![id,account,raw]).unwrap();
            db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,?2,1,?3,?4)",params![account,folder,uid,id]).unwrap();
            db.execute("INSERT INTO processing_jobs(message_id,kind,status) VALUES(?1,'mime','completed')",[id]).unwrap();
            let header=serde_json::json!({"address":sender,"sender":sender,"subject":"request","account":"sales@example.test","uid":uid,"validity":1,"folder":folder,"message_id":format!("<{id}@example.test>")}).to_string();
            db.execute("INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES(?1,?2,1,?3,?2,1,1700000000)",params![account,folder,uid]).unwrap();
            db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,?2,1,?3,?4,1700000000)",params![account,folder,uid,header]).unwrap();
        }
        assert_eq!(process_mail_requests(&mut db).unwrap(),1);
        assert_eq!(process_mail_requests(&mut db).unwrap(),0);
        let count:i64=db.query_row("SELECT count(*) FROM sales_requests",[],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
        let count:i64=db.query_row("SELECT count(*) FROM processing_jobs WHERE kind='mail-request'",[],|r|r.get(0)).unwrap();
        assert_eq!(count,3);
        let (facts,_)=crate::commercial::canonical_sales(&db).unwrap();
        assert_eq!(facts.len(),1);
        assert_eq!(facts[0]["origin"],"mail_text");
        assert_eq!(facts[0]["documentType"],"request");
        assert_eq!(facts[0]["included"],true);
        assert!(facts[0]["documentId"].is_null());
        assert!(facts[0]["externalNumber"].is_null());
        assert_eq!(facts[0]["items"][0]["name"],"ККТ-61А");
        let detail=crate::commercial::drilldown(&db,facts[0]["reference"].as_str().unwrap()).unwrap();
        assert_eq!(detail["messages"].as_array().unwrap().len(),1);
        assert_eq!(detail["fact"]["kind"],"request");
        assert!(detail["documents"].as_array().unwrap().is_empty());
        assert_eq!(detail["fact"]["requirements"][0]["kind"],"invoice");
        let control=crate::control::list_cases(&db,&crate::control::ControlFilter::default(),1700003600).unwrap();
        assert!(control["cases"].as_array().unwrap().iter().any(|c|c["type"]=="request_no_response" && c["primaryMessage"]["messageId"]=="text-demand"));
    }

    #[test]
    fn classifies_request_extracts_requisites_items_and_provenance_idempotently() {
        let (mut db, document) = db_with_doc("request.pdf", b"pdf");
        let text = "Заявка № 42 от 01.02.2026\nЗаказчик: ООО Ромашка, ИНН 7707083893, КПП 773601001\nСрок поставки до 15.03.2026\nПросим поставить:\n1. Подшипник 6205 4 шт";
        let extraction = add_extraction(&db, document, text);
        let block_id: i64 = db.query_row("SELECT id FROM document_blocks WHERE extraction_id=?1 AND ordinal=0", [extraction], |r| r.get(0)).unwrap();
        assert_eq!(process_selected(&mut db).unwrap(), 1);
        assert_eq!(process_selected(&mut db).unwrap(), 0, "unchanged document is idempotent");
        let detail = document_detail(&db, 1).unwrap();
        assert_eq!(detail["classification"]["kind"], "request");
        assert_eq!(detail["classification"]["reasons"].as_array().unwrap().len() > 0, true);
        assert_eq!(detail["classification"]["fields"].as_array().unwrap().iter().any(|f| f["field"] == "inn" && f["value"] == "7707083893"), true);
        let request: (String, String, String) = db.query_row("SELECT customer_name,external_number,requested_delivery_date FROM sales_requests WHERE document_id=?1", [document], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(request, ("ООО Ромашка".into(), "42".into(), "15.03.2026".into()));
        let items = detail["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["name"], "Подшипник 6205");
        assert_eq!(items[0]["quantity"], "4");
        assert_eq!(items[0]["unit"], "шт");
        assert!(items[0]["evidence"].as_array().unwrap().iter().any(|e| e["blockId"] == block_id && e["excerpt"].as_str().unwrap().contains("Подшипник")));
        // Revisions are appended only when derived content changes.
        let revisions = |db: &Connection| -> i64 { db.query_row("SELECT count(*) FROM sales_request_revisions", [], |r| r.get(0)).unwrap() };
        assert_eq!(revisions(&db), 1);
        db.execute("UPDATE document_blocks SET text=?2 WHERE id=?1", params![block_id, "Заявка № 42 от 01.02.2026\nЗаказчик: ООО Ромашка\n1. Подшипник 6205 6 шт"]).unwrap();
        // Stored classification version remains; force a retry by changing its fingerprint/version.
        db.execute("UPDATE document_classifications SET fingerprint='changed',version='0' WHERE document_id=?1", [document]).unwrap();
        assert_eq!(process_selected(&mut db).unwrap(), 1);
        assert_eq!(revisions(&db), 2);
        assert_eq!(document_detail(&db, 1).unwrap()["items"][0]["quantity"], "6");
    }

    #[test]
    fn extracts_table_items_with_cell_provenance_and_classifies_offer() {
        let (mut db, document) = db_with_doc("kp.pdf", b"pdf");
        let extraction = add_extraction(&db, document, "Коммерческое предложение № КП-7\nНаименование | Артикул | Кол-во | Ед. | Производитель\nНасос | NP-10 | 2 | шт | Grundfos");
        let table_locator = serde_json::json!({"page": 1}).to_string();
        db.execute("INSERT INTO document_tables(extraction_id,ordinal,title,locator_json) VALUES(?1,0,'Таблица',?2)", params![extraction, table_locator]).unwrap();
        let table = db.last_insert_rowid();
        let rows = [
            (1, 1, "Наименование"), (1, 2, "Артикул"), (1, 3, "Кол-во"), (1, 4, "Ед."), (1, 5, "Производитель"),
            (2, 1, "Насос"), (2, 2, "NP-10"), (2, 3, "2"), (2, 4, "шт"), (2, 5, "Grundfos"),
        ];
        for (row, col, text) in rows {
            db.execute("INSERT INTO document_cells(table_id,row_index,column_index,raw_text) VALUES(?1,?2,?3,?4)", params![table, row, col, text]).unwrap();
        }
        let name_cell: i64 = db.query_row("SELECT id FROM document_cells WHERE table_id=?1 AND row_index=2 AND column_index=1", [table], |r| r.get(0)).unwrap();
        assert_eq!(process_selected(&mut db).unwrap(), 1);
        let detail = document_detail(&db, 1).unwrap();
        assert_eq!(detail["classification"]["kind"], "commercial_offer");
        let item = &detail["items"][0];
        assert_eq!(item["name"], "Насос");
        assert_eq!(item["article"], "NP-10");
        assert_eq!(item["manufacturer"], "Grundfos");
        assert_eq!(item["quantity"], "2");
        assert_eq!(item["unit"], "шт");
        assert!(item["evidence"].as_array().unwrap().iter().any(|e| e["cellId"] == name_cell && e["field"] == "name"));
        assert_eq!(db.query_row("SELECT count(*) FROM sales_request_revisions WHERE request_id=1", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn classifies_invoice_and_ocr_only_request_without_inventing_fields() {
        let (mut db, invoice_doc) = db_with_doc("invoice.pdf", b"pdf");
        add_extraction(&db, invoice_doc, "Счет на оплату № Т-1 от 12 марта 2026 г.\nПоставщик ИНН 7707083893\nПокупатель ИНН 500100732259\nТовары (работы, услуги)\n1 00001   Деталь   2   шт   920,00   22%   331,80   1 840,00\nИтого: 1 840,00\nВ т.ч. НДС (22%): 331,80\nИтого с НДС: 1 840,00\nВсего наименований 1, на сумму 1 840,00 RUB");
        assert_eq!(process_selected(&mut db).unwrap(), 1);
        let detail = document_detail(&db, 1).unwrap();
        assert_eq!(detail["classification"]["kind"], "invoice");
        assert_eq!(detail["classification"]["fields"].as_array().unwrap().iter().any(|f| f["field"] == "inn" && f["value"].as_str().unwrap().contains("500100732259")), true);

        // OCR-only document (image) uses OCR page text and keeps excerpt evidence without block/cell ids.
        let (mut ocr_db, ocr_doc) = db_with_doc("scan.png", b"png");
        ocr_db.execute("INSERT INTO ocr_runs(document_id,image_hash,engine,version,language,status) VALUES(?1,'h','tesseract','1','rus+eng','completed')", [ocr_doc]).unwrap();
        let run: i64 = ocr_db.last_insert_rowid();
        ocr_db.execute("INSERT INTO ocr_pages(run_id,page_number,status,text) VALUES(?1,1,'verified','Заявка № 9\nПросим поставить: 3. Кабель ВВГ 3x2.5 10 м')", [run]).unwrap();
        assert_eq!(process_selected(&mut ocr_db).unwrap(), 1);
        let ocr_detail = document_detail(&ocr_db, 1).unwrap();
        assert_eq!(ocr_detail["classification"]["kind"], "request");
        assert_eq!(ocr_detail["classification"]["extractionId"], serde_json::Value::Null);
        assert_eq!(ocr_detail["items"][0]["name"], "Кабель ВВГ 3x2.5");
        assert_eq!(ocr_detail["items"][0]["quantity"], "10");
        assert_eq!(ocr_detail["items"][0]["unit"], "м");
        assert_eq!(ocr_detail["items"][0]["evidence"][0]["blockId"], serde_json::Value::Null);
    }

    #[test]
    fn commercial_fields_conditions_and_legacy_doc_are_extracted() {
        // Offer with explicit delivery/payment terms and validity date.
        let (mut db, document) = db_with_doc("offer.pdf", b"pdf");
        add_extraction(&db, document, "Коммерческое предложение № КП-9\nЗаказчик: ООО Вектор, ИНН 7707083893\nУсловия оплаты: предоплата 50%\nУсловия поставки: самовывоз\nПредложение действительно до 20.03.2026\nАдрес: г. Москва, ул. Тестовая, 1");
        assert_eq!(process_selected(&mut db).unwrap(), 1);
        let detail = document_detail(&db, 1).unwrap();
        assert_eq!(detail["classification"]["kind"], "commercial_offer");
        let fields = detail["classification"]["fields"].as_array().unwrap();
        let value = |name: &str| fields.iter().find(|f| f["field"] == name).and_then(|f| f["value"].as_str()).unwrap_or("");
        assert_eq!(value("payment_terms"), "предоплата 50%");
        assert_eq!(value("delivery_terms"), "самовывоз");
        assert_eq!(value("offer_validity"), "20.03.2026");
        assert!(value("address").contains("Москва"));

        // Legacy Word 97-2003 .doc goes through the real extraction and classification pipeline.
        let (mut doc_db, doc_document) = db_with_doc("Карточка предприятия.doc", &crate::docx_extraction::legacy_doc_fixture());
        doc_db.execute("INSERT OR IGNORE INTO processing_jobs(message_id,kind,version,status) VALUES('m1','mime',1,'completed')", []).unwrap();
        crate::document_extraction::process_for_message(&mut doc_db, Some("m1")).unwrap();
        assert_eq!(process_selected(&mut doc_db).unwrap(), 1);
        let doc_detail = document_detail(&doc_db, 1).unwrap();
        assert_eq!(doc_detail["documentId"], doc_document);
        assert_eq!(doc_detail["classification"]["kind"], "unknown");
        assert!(doc_detail["classification"]["reasons"].as_array().unwrap().iter().any(|r| r.as_str().unwrap_or("").contains("реквизиты")));
        let doc_fields = doc_detail["classification"]["fields"].as_array().unwrap();
        assert!(doc_fields.iter().any(|f| f["field"] == "inn" && f["value"] == "7707083893"));
        assert!(doc_fields.iter().any(|f| f["field"] == "kpp" && f["value"] == "773601001"));
        let paragraph: String = doc_db.query_row("SELECT text FROM document_blocks WHERE kind='paragraph' LIMIT 1", [], |r| r.get(0)).unwrap();
        assert!(paragraph.contains("Карточка предприятия"));
    }

    #[test]
    fn manual_edits_are_preserved_with_original_values_revisions_and_reanalysis_merge() {
        let (mut db, document) = db_with_doc("request.pdf", b"pdf");
        let extraction = add_extraction(&db, document, "Заявка № 42 от 01.02.2026\nЗаказчик: ООО Ромашка, ИНН 7707083893\nСрок поставки до 15.03.2026\nПросим поставить:\n1. Подшипник 6205 4 шт");
        assert_eq!(process_selected(&mut db).unwrap(), 1);
        let initial = document_detail(&db, 1).unwrap();
        let item_id = initial["items"][0]["id"].as_i64().unwrap();
        let edits = DocumentEditInput {
            status: None,
            fields: vec![
                FieldEdit { field: "customer_name".into(), value: "Manual Customer".into() },
                FieldEdit { field: "payment_terms".into(), value: "Net 30".into() },
            ],
            items: vec![ItemEdit {
                id: item_id,
                name: Some("Bearing manual".into()),
                article: None,
                manufacturer: Some("SKF".into()),
                quantity: Some("7".into()),
                unit: Some("шт".into()),
                attributes: Some(serde_json::json!({"price": "1200.00"})),
            }],
        };
        let edited = apply_manual_edit(&mut db, 1, &edits).unwrap();
        assert_eq!(edited["classification"]["status"], "verified");
        let fields = edited["classification"]["fields"].as_array().unwrap();
        let customer = fields.iter().find(|f| f["field"] == "customer_name").unwrap();
        assert_eq!(customer["value"], "Manual Customer");
        assert_eq!(customer["manual"], true);
        assert_eq!(customer["originalValue"], "ООО Ромашка");
        let payment = fields.iter().find(|f| f["field"] == "payment_terms").unwrap();
        assert_eq!(payment["value"], "Net 30");
        assert_eq!(payment["manual"], true);
        let request: String = db.query_row("SELECT customer_name FROM sales_requests WHERE document_id=?1", [document], |r| r.get(0)).unwrap();
        assert_eq!(request, "Manual Customer");
        let item = &edited["items"][0];
        assert_eq!(item["name"], "Bearing manual");
        assert_eq!(item["manufacturer"], "SKF");
        assert_eq!(item["quantity"], "7");
        assert_eq!(item["attributes"]["price"], "1200.00");
        assert!(item["evidence"].as_array().unwrap().iter().any(|e| e["field"] == "manual:quantity"));
        let original_item: String = db.query_row("SELECT original_json FROM sales_manual_edits WHERE document_id=?1 AND entity='item' AND target_key=?2", params![document, item_id.to_string()], |r| r.get(0)).unwrap();
        assert!(original_item.contains("Подшипник 6205") && original_item.contains("\"4\""));
        let revision_count = |db: &Connection| -> i64 { db.query_row("SELECT count(*) FROM sales_request_revisions WHERE request_id=1", [], |r| r.get(0)).unwrap() };
        assert_eq!(revision_count(&db), 2, "manual edit adds revision with history");
        let first_snapshot: String = db.query_row("SELECT snapshot_json FROM sales_request_revisions WHERE request_id=1 ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
        assert!(first_snapshot.contains("ООО Ромашка") && first_snapshot.contains("Подшипник 6205"));

        // Automatic re-analysis after document change must preserve confirmed/manual values
        // while updating untouched automatic values.
        db.execute("UPDATE document_blocks SET text=?2 WHERE extraction_id=?1 AND ordinal=0", params![extraction, "Заявка № 43 от 01.02.2026\nЗаказчик: ООО Другая\nСрок поставки до 20.03.2026\nПросим поставить:\n1. Подшипник 6206 9 шт"]).unwrap();
        let reanalyzed = reanalyze_document(&mut db, 1).unwrap();
        assert!(reanalyzed);
        let after = document_detail(&db, 1).unwrap();
        let fields = after["classification"]["fields"].as_array().unwrap();
        let customer = fields.iter().find(|f| f["field"] == "customer_name").unwrap();
        assert_eq!(customer["value"], "Manual Customer");
        assert_eq!(customer["originalValue"], "ООО Ромашка");
        assert_eq!(fields.iter().find(|f| f["field"] == "payment_terms").unwrap()["value"], "Net 30");
        let number = fields.iter().find(|f| f["field"] == "external_number").unwrap();
        assert_eq!(number["value"], "43", "untouched automatic field updates");
        let item = &after["items"][0];
        assert_eq!(item["name"], "Bearing manual");
        assert_eq!(item["quantity"], "7");
        assert_eq!(item["manufacturer"], "SKF");
        assert_eq!(after["classification"]["status"], "verified");
        assert!(after["revisions"].as_array().unwrap().len() >= 3);
        let original_field: String = db.query_row("SELECT original_json FROM sales_manual_edits WHERE document_id=?1 AND entity='field' AND target_key='customer_name'", [document], |r| r.get(0)).unwrap();
        assert!(original_field.contains("ООО Ромашка"));
        // Confirming/rejecting is stored as an auditable override and survives re-analysis.
        let rejected = apply_manual_edit(&mut db, 1, &DocumentEditInput { status: Some("rejected".into()), ..Default::default() }).unwrap();
        assert_eq!(rejected["classification"]["status"], "rejected");
        reanalyze_document(&mut db, 1).unwrap();
        assert_eq!(document_detail(&db, 1).unwrap()["classification"]["status"], "rejected");
        assert!(apply_manual_edit(&mut db, 1, &DocumentEditInput { fields: vec![FieldEdit { field: "unknown_field".into(), value: "x".into() }], ..Default::default() }).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}
