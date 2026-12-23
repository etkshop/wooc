//! Explicit opt-in AI layer. Only the deterministic local mock provider is
//! shipped; no request leaves the device and nothing is ever sent automatically.
use crate::search::{self, SearchDocumentSource, SearchFilters};
use crate::{MailPageAccount, UnifiedMailItem};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const PROVIDER: &str = "mock";
const MODEL: &str = "local-mock-v1";
const DRAFT_PROMPT_VERSION: &str = "draft-v1";
const SEARCH_PROMPT_VERSION: &str = "search-v1";

fn setting(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT payload FROM settings WHERE key=?1", [key], |r| r.get(0)).optional().ok().flatten()
}

fn set_setting(db: &Connection, key: &str, value: &str) -> Result<(), String> {
    db.execute(
        "INSERT INTO settings(key,payload) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload",
        params![key, value],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn enabled(db: &Connection) -> bool {
    setting(db, "ai-enabled").as_deref() == Some("true")
}

fn ensure_enabled(db: &Connection) -> Result<(), String> {
    if !enabled(db) {
        return Err("AI-функции отключены. Включите их явно в настройках интеграций.".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct AiSource {
    pub kind: String,
    pub id: Option<i64>,
    pub label: String,
    pub excerpt: Option<String>,
    pub message_id: Option<String>,
    pub attachment_id: Option<i64>,
    pub page: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct DraftContext {
    pub subject: String,
    pub sender: String,
    pub address: String,
    pub body: String,
    pub organization: Option<String>,
    pub organization_inn: Option<String>,
    pub manager: Option<String>,
    pub sources: Vec<AiSource>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DraftResult {
    pub subject: String,
    pub body: String,
    pub html: Option<String>,
}

pub(super) trait AiProvider {
    fn name(&self) -> &str;
    fn model(&self) -> &str;
    fn draft(&self, context: &DraftContext, mode: &str, style: &str) -> Result<DraftResult, String>;
    fn interpret_search(&self, query: &str, now: i64) -> SearchInterpretation;
}

struct MockProvider;

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn plain_excerpt(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(240).collect()
}

impl AiProvider for MockProvider {
    fn name(&self) -> &str { PROVIDER }
    fn model(&self) -> &str { MODEL }

    fn draft(&self, context: &DraftContext, mode: &str, style: &str) -> Result<DraftResult, String> {
        // Deterministic local draft: acknowledges the message and asks for
        // clarification instead of inventing prices, dates, availability or statuses.
        let style = style.trim().to_lowercase();
        let brief = style.contains("кратк") || style.contains("short");
        let subject = if context.subject.trim().is_empty() {
            "Без темы".to_string()
        } else {
            context.subject.trim().to_string()
        };
        let mut lines: Vec<String> = vec!["Здравствуйте!".into(), String::new()];
        match mode {
            "forward" => {
                lines.push("Пересылаю материалы по теме обращения для ознакомления.".into());
            }
            "clarification" => {
                lines.push("Уточните, пожалуйста, детали запроса, чтобы мы могли подготовить корректный ответ.".into());
            }
            _ => {
                if let Some(org) = context.organization.as_deref().filter(|o| !o.trim().is_empty()) {
                    if context.organization_inn.as_deref().is_some_and(|inn| !inn.trim().is_empty()) {
                        lines.push(format!("Благодарю за сообщение по организации «{org}»."));
                    } else {
                        lines.push(format!("Благодарю за сообщение по организации «{org}»."));
                    }
                } else if !brief {
                    lines.push("Благодарю за сообщение.".into());
                }
                if !brief {
                    lines.push(format!("Тема: «{subject}». Я получил материалы и вернусь с ответом после проверки деталей.", ));
                } else {
                    lines.push("Я получил ваше сообщение и вернусь с ответом.".into());
                }
                lines.push("Если требуется срочно уточнить вопрос, пожалуйста, напишите дополнительные детали.".into());
            }
        }
        lines.push(String::new());
        lines.push("С уважением,".into());
        let body = lines.join("\n");
        let html = body
            .split('\n')
            .map(|line| {
                let escaped = line
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                if escaped.is_empty() { "<p><br></p>".to_string() } else { format!("<p>{escaped}</p>") }
            })
            .collect::<String>();
        Ok(DraftResult { subject, body, html: Some(html) })
    }

    fn interpret_search(&self, query: &str, now: i64) -> SearchInterpretation {
        interpret_search_query(query, now)
    }
}

fn provider_for(db: &Connection) -> Result<Box<dyn AiProvider>, String> {
    match setting(db, "ai-provider").as_deref().unwrap_or(PROVIDER) {
        "mock" => Ok(Box::new(MockProvider)),
        other => Err(format!("AI-провайдер «{other}» не настроен. Доступен только локальный mock-провайдер.")),
    }
}

fn load_context(db: &Connection, mail_id: i64) -> Result<DraftContext, String> {
    let row: Option<(String, String, u32, u32, String)> = db
        .query_row(
            "SELECT lm.account,lm.folder,lm.validity,lm.uid,h.payload FROM local_mail lm JOIN headers h USING(account,folder,validity,uid) WHERE lm.id=?1",
            [mail_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((account, folder, validity, uid, payload)) = row else {
        return Err("Письмо не найдено в локальном кэше".into());
    };
    let header: serde_json::Value = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
    let subject = header.get("subject").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let sender = header.get("sender").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let address = header.get("address").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let message_id = header.get("message_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let body: String = db
        .query_row(
            "SELECT coalesce(json_extract(payload,'$.text'),'') FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![account, folder, validity, uid],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .unwrap_or_else(|| header.get("preview").and_then(|v| v.as_str()).unwrap_or("").to_string());
    let body = truncate_chars(&body, 6000);
    let mut sources = vec![AiSource {
        kind: "mail".into(),
        id: Some(mail_id),
        label: format!("Письмо: {subject}"),
        excerpt: Some(plain_excerpt(&body)),
        message_id: (!message_id.is_empty()).then(|| message_id.clone()),
        attachment_id: None,
        page: None,
    }];
    // Related thread messages, only their header metadata and short excerpts.
    let related = {
        let mut stmt = db
            .prepare(
                "SELECT DISTINCT lm.id,coalesce(json_extract(h.payload,'$.subject'),''),coalesce(json_extract(h.payload,'$.sender'),''),coalesce(json_extract(b.payload,'$.text'),'') \
                 FROM mail_thread_keys k1
                 JOIN mail_thread_keys k2 ON k2.account=k1.account AND k2.thread_key=k1.thread_key
                 JOIN mail_locations l ON l.account=k2.account AND l.folder=k2.folder AND l.validity=k2.validity AND l.uid=k2.uid
                 JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid
                 JOIN headers h ON h.account=lm.account AND h.folder=lm.folder AND h.validity=lm.validity AND h.uid=lm.uid
                 LEFT JOIN bodies b ON b.account=lm.account AND b.folder=lm.folder AND b.validity=lm.validity AND b.uid=lm.uid
                 WHERE k1.account=?1 AND k1.folder=?2 AND k1.validity=?3 AND k1.uid=?4 AND lm.id<>?5
                 ORDER BY lm.date_utc DESC LIMIT 4",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![account, folder, validity, uid, mail_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    for (id, subject, sender, text) in related {
        sources.push(AiSource {
            kind: "thread".into(),
            id: Some(id),
            label: format!("Переписка: {subject} — {sender}"),
            excerpt: Some(plain_excerpt(&truncate_chars(&text, 2000))),
            message_id: None,
            attachment_id: None,
            page: None,
        });
    }
    // CRM context via verified local link or sender domain/email.
    let org: Option<(i64, Option<String>, String, Option<String>, Option<String>)> = db
        .query_row(
            "SELECT o.id,o.name,o.inn,(SELECT m.name FROM crm_managers m WHERE m.id=o.manager_id),o.region \
             FROM crm_verified_mail_links lo JOIN organizations o ON o.id=lo.organization_id \
             WHERE lo.local_id=?1 AND o.archived_at IS NULL AND o.merged_into_id IS NULL ORDER BY o.id LIMIT 1",
            [mail_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let org = match org {
        Some(value) => Some(value),
        None => {
            let matched: Option<i64> = db
                .query_row(
                    "SELECT o.id FROM organizations o WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL AND (EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND e.normalized=lower(trim(?1))) OR EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=o.id AND d.domain=lower(substr(?1,instr(?1,'@')+1)) AND instr(?1,'@')>0) OR EXISTS(SELECT 1 FROM organization_contacts oc JOIN crm_contact_emails ce ON ce.contact_id=oc.contact_id WHERE oc.organization_id=o.id AND ce.normalized=lower(trim(?1)))) ORDER BY o.id LIMIT 1",
                    [address.trim()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            match matched {
                Some(id) => db
                    .query_row(
                        "SELECT id,name,inn,(SELECT m.name FROM crm_managers m WHERE m.id=organizations.manager_id),region FROM organizations WHERE id=?1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?,
                None => None,
            }
        }
    };
    let mut organization = None;
    let mut organization_inn = None;
    let mut manager = None;
    if let Some((id, name, inn, manager_name, region)) = org {
        organization = name.clone().or_else(|| Some(format!("ИНН {inn}")));
        organization_inn = Some(inn.clone());
        manager = manager_name.clone();
        sources.push(AiSource {
            kind: "crm".into(),
            id: Some(id),
            label: format!("Организация: {}", name.clone().unwrap_or_else(|| format!("ИНН {inn}"))),
            excerpt: Some([Some(format!("ИНН {inn}")), manager_name.map(|m| format!("Менеджер: {m}")), region.map(|r| format!("Регион: {r}"))].into_iter().flatten().collect::<Vec<_>>().join(" · ")),
            message_id: None,
            attachment_id: None,
            page: None,
        });
    }
    // Extracted document/invoice/OCR snippets for the current message.
    let docs = {
        let mut stmt = db
            .prepare(
                "SELECT a.id,a.filename, \
                    coalesce((SELECT b.text FROM document_extractions e JOIN document_blocks b ON b.extraction_id=e.id WHERE e.document_id=d.id AND e.status='completed' AND b.kind IN ('page','paragraph') ORDER BY b.ordinal LIMIT 1),''), \
                    coalesce((SELECT p.text FROM ocr_runs r JOIN ocr_pages p ON p.run_id=r.id WHERE r.document_id=d.id AND r.status='completed' AND p.status<>'rejected' ORDER BY p.page_number LIMIT 1),'') \
                 FROM attachments a JOIN documents d ON d.attachment_id=a.id JOIN mail_locations l ON l.message_id=a.message_id \
                 WHERE l.account=?1 AND l.folder=?2 AND l.validity=?3 AND l.uid=?4 \
                   AND (lower(a.filename) LIKE '%.pdf' OR lower(a.filename) LIKE '%.doc' OR lower(a.filename) LIKE '%.docx' OR lower(a.filename) LIKE '%.xls' OR lower(a.filename) LIKE '%.xlsx' OR lower(a.filename) LIKE '%.png' OR lower(a.filename) LIKE '%.jpg' OR lower(a.filename) LIKE '%.jpeg' OR lower(a.filename) LIKE '%.tif' OR lower(a.filename) LIKE '%.tiff') \
                 ORDER BY a.id LIMIT 4",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![account, folder, validity, uid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    for (attachment_id, filename, extracted, ocr) in docs {
        let text = if !extracted.trim().is_empty() { extracted } else { ocr };
        sources.push(AiSource {
            kind: "document".into(),
            id: None,
            label: format!("Документ: {filename}"),
            excerpt: Some(plain_excerpt(&text)),
            message_id: (!message_id.is_empty()).then(|| message_id.clone()),
            attachment_id: Some(attachment_id),
            page: Some(1),
        });
    }
    Ok(DraftContext {
        subject,
        sender,
        address,
        body,
        organization,
        organization_inn,
        manager,
        sources,
    })
}

fn generate_draft(
    db: &Connection,
    mail_id: i64,
    mode: &str,
    style: &str,
) -> Result<serde_json::Value, String> {
    ensure_enabled(db)?;
    if !matches!(mode, "reply" | "clarification" | "forward") {
        return Err("Некорректный режим AI-черновика".into());
    }
    let provider = provider_for(db)?;
    let context = load_context(db, mail_id)?;
    let result = provider.draft(&context, mode, style)?;
    let input = serde_json::json!({
        "mailId": mail_id,
        "subject": context.subject,
        "sender": context.sender,
        "mode": mode,
        "style": truncate_chars(style, 500),
        "sources": context.sources,
    });
    let output = serde_json::json!({
        "subject": result.subject,
        "body": result.body,
        "html": result.html,
        "provider": provider.name(),
        "model": provider.model(),
        "sources": context.sources,
        "requiresReview": true,
        "canAutoSend": false,
    });
    let internal_message_id: Option<String> = db
        .query_row(
            "SELECT l.message_id FROM local_mail lm JOIN mail_locations l USING(account,folder,validity,uid) WHERE lm.id=?1",
            [mail_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let mut value = output;
    if let Some(internal_id) = internal_message_id {
        db.execute(
            "INSERT INTO analysis_runs(message_id,provider,model,prompt_version,status,input_json,result_json) VALUES(?1,?2,?3,?4,'completed',?5,?6)",
            params![
                internal_id,
                provider.name(),
                provider.model(),
                DRAFT_PROMPT_VERSION,
                input.to_string(),
                value.to_string()
            ],
        ).map_err(|e| e.to_string())?;
        value["runId"] = serde_json::json!(db.last_insert_rowid());
    } else {
        value["runId"] = serde_json::Value::Null;
    }
    Ok(value)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchInterpretation {
    pub query: String,
    pub filters: SearchFilters,
    pub explanation: Vec<String>,
    pub caveats: Vec<String>,
}

fn day_bounds(now: i64, offset_days: i64) -> (i64, i64) {
    let day = 86_400;
    let start = now.div_euclid(day) * day + offset_days * day;
    (start, start + day - 1)
}

fn interpret_search_query(input: &str, now: i64) -> SearchInterpretation {
    let original = input.trim().to_string();
    let mut lower = original.to_lowercase();
    let mut filters = SearchFilters::default();
    let mut explanation = Vec::new();
    let mut caveats = Vec::new();

    let date_match = [
        ("сегодня", 0i64),
        ("вчера", -1i64),
    ].into_iter().find(|(word, _)| lower.contains(word));
    if let Some((word, offset)) = date_match {
        let (from, to) = day_bounds(now, offset);
        filters.date_from = Some(from);
        filters.date_to = Some(to);
        explanation.push(format!("Период: {word}"));
        lower = lower.replace(word, " ");
    } else if let Some(pos) = lower.find("за последние ") {
        let tail = &lower[pos + "за последние ".len()..];
        let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(days) = digits.parse::<i64>() {
            let days = days.clamp(1, 3650);
            filters.date_from = Some(now - days * 86_400);
            filters.date_to = Some(now);
            explanation.push(format!("Период: последние {days} дн."));
            let phrase = format!("за последние {digits}");
            lower = lower.replacen(&phrase, " ", 1);
        }
    } else if lower.contains("за неделю") || lower.contains("последнюю неделю") {
        filters.date_from = Some(now - 7 * 86_400);
        filters.date_to = Some(now);
        explanation.push("Период: последние 7 дней".into());
        lower = lower.replace("за неделю", " ").replace("последнюю неделю", " ");
    } else if lower.contains("за месяц") || lower.contains("последний месяц") {
        filters.date_from = Some(now - 30 * 86_400);
        filters.date_to = Some(now);
        explanation.push("Период: последние 30 дней".into());
        lower = lower.replace("за месяц", " ").replace("последний месяц", " ");
    } else if lower.contains("за год") || lower.contains("последний год") {
        filters.date_from = Some(now - 365 * 86_400);
        filters.date_to = Some(now);
        explanation.push("Период: последние 365 дней".into());
        lower = lower.replace("за год", " ").replace("последний год", " ");
    }

    if lower.contains("непрочитанн") || lower.contains("не прочитан") || lower.contains("unread") {
        filters.unread = Some(true);
        explanation.push("Фильтр: непрочитанные".into());
        for token in ["непрочитанные", "непрочитанных", "непрочитанным", "непрочитанное", "не прочитанные", "не прочитанных", "unread"] {
            lower = lower.replace(token, " ");
        }
    } else if lower.contains("прочитанн") {
        filters.unread = Some(false);
        explanation.push("Фильтр: прочитанные".into());
        lower = lower.replace("прочитанные", " ").replace("прочитанных", " ");
    }
    if lower.contains("без вложений") {
        filters.has_attachment = Some(false);
        explanation.push("Фильтр: без вложений".into());
        lower = lower.replace("без вложений", " ");
    } else if lower.contains("с вложением") || lower.contains("с вложениями") || lower.contains("вложениями") || lower.contains("вложения") {
        filters.has_attachment = Some(true);
        explanation.push("Фильтр: с вложениями".into());
        for token in ["с вложением", "с вложениями", "вложениями", "вложения"] {
            lower = lower.replace(token, " ");
        }
    }
    if lower.contains("звёзд") || lower.contains("звезд") || lower.contains("избранн") {
        filters.starred = Some(true);
        explanation.push("Фильтр: важные/звёздные".into());
        for token in ["звёздные", "звёздных", "звездные", "звездных", "избранные", "избранных"] {
            lower = lower.replace(token, " ");
        }
    }
    if lower.contains("оплат") || lower.contains("оплачен") || lower.contains("задолжен") || lower.contains("долг") {
        caveats.push("Достоверных данных об оплате в локальной базе нет: статус оплаты не выводится из текста писем и требует проверки.".into());
        explanation.push("Статус оплаты не интерпретируется как факт".into());
    }
    // Optional sender filter only for explicit email or quoted phrase.
    if let Some(pos) = lower.find(" от ") {
        let tail = lower[pos + 4..].trim_start();
        let token = tail.split_whitespace().next().unwrap_or("").trim_matches('"').trim_matches('«').trim_matches('»');
        if token.contains('@') && token.contains('.') {
            filters.sender = token.to_string();
            explanation.push(format!("Отправитель: {token}"));
            let removed = format!("от {token}");
            lower = lower.replacen(&removed, " ", 1);
        }
    }
    // Drop only obvious natural-language command words; preserve identifiers.
    for stop in ["найди", "покажи", "найти", "письма", "письмо", "сообщения", "документы", "документ"] {
        lower = lower.replace(stop, " ");
    }
    let query = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    filters.query = String::new();
    SearchInterpretation { query, filters, explanation, caveats }
}

const MAX_AI_SEARCH_RESULTS: i64 = 100;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AiSearchResponse {
    pub query: String,
    pub interpreted: SearchInterpretation,
    pub items: Vec<UnifiedMailItem>,
    pub crm_organizations: Vec<search::CrmSearchOrg>,
    pub crm_contacts: Vec<search::CrmSearchContact>,
    pub sources: Vec<SearchDocumentSource>,
    pub facts: Vec<String>,
    pub hypotheses: Vec<String>,
    pub caveats: Vec<String>,
    pub provider: String,
    pub model: String,
    pub prompt_version: String,
}

fn ai_search(
    db: &Connection,
    accounts: &[MailPageAccount],
    query: &str,
    limit: i64,
) -> Result<AiSearchResponse, String> {
    ensure_enabled(db)?;
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Введите поисковый запрос".into());
    }
    let provider = provider_for(db)?;
    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let interpreted = provider.interpret_search(trimmed, now);
    let limit = limit.clamp(1, MAX_AI_SEARCH_RESULTS);
    let page = search::search_cache_extended(
        db,
        accounts,
        &interpreted.query,
        Some(&interpreted.filters),
        None,
        limit as u32,
    )?;
    let mut facts = vec![
        format!("Найдено писем: {}", page.items.len()),
        format!("Найдено документов-источников: {}", page.sources.len()),
        format!("Организаций в CRM: {}, контактов: {}", page.crm_organizations.len(), page.crm_contacts.len()),
    ];
    for item in &interpreted.explanation {
        facts.push(format!("Интерпретация запроса: {item}"));
    }
    let mut hypotheses = Vec::new();
    if !page.items.is_empty() {
        hypotheses.push("Совпадения основаны на локальном полнотекстовом и документном поиске; проверьте точные источники перед выводами.".into());
    } else {
        hypotheses.push("Точных совпадений по локальным данным не найдено; формулировка запроса могла быть иной.".into());
    }
    if !page.sources.is_empty() {
        hypotheses.push("Текст документа может содержать неоднозначные или распознанные OCR-символы.".into());
    }
    let mut caveats = interpreted.caveats.clone();
    caveats.push("AI-поиск не изменяет и не отправляет письма; результаты и источники локальные.".into());
    Ok(AiSearchResponse {
        query: trimmed.to_string(),
        interpreted,
        items: page.items,
        crm_organizations: page.crm_organizations,
        crm_contacts: page.crm_contacts,
        sources: page.sources,
        facts,
        hypotheses,
        caveats,
        provider: provider.name().into(),
        model: provider.model().into(),
        prompt_version: SEARCH_PROMPT_VERSION.into(),
    })
}

#[tauri::command(async)]
pub(super) fn ai_status(app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    Ok(serde_json::json!({
        "enabled": enabled(&db),
        "provider": setting(&db, "ai-provider").unwrap_or_else(|| PROVIDER.into()),
        "model": MODEL,
        "localOnly": true,
        "canAutoSend": false,
    }))
}

#[tauri::command(async)]
pub(super) fn ai_draft_reply(
    mail_id: i64,
    mode: Option<String>,
    style: Option<String>,
    app_handle: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    generate_draft(&db, mail_id, mode.as_deref().unwrap_or("reply"), style.as_deref().unwrap_or(""))
}

#[tauri::command(async)]
pub(super) fn ai_search_mail(
    accounts: Vec<MailPageAccount>,
    query: String,
    limit: Option<i64>,
    app_handle: tauri::AppHandle,
) -> Result<AiSearchResponse, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    ai_search(&db, &accounts, &query, limit.unwrap_or(30))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        super::super::open_cache(std::path::Path::new(":memory:")).unwrap()
    }

    fn seed_mail(db: &Connection, uid: u32, subject: &str, address: &str, text: &str, unread: bool) -> i64 {
        let account = r#"["imap.example.test",993,"alex"]"#;
        let payload = serde_json::json!({
            "account": account, "folder": "INBOX", "validity": 1, "uid": uid, "key": format!("1:{uid}"),
            "sender": "Клиент", "address": address, "subject": subject, "date": "", "message_id": format!("<{uid}@example.test>"),
            "unread": unread, "starred": false, "preview": text
        }).to_string();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',1,?2,?3,unixepoch())", params![account, uid, payload]).unwrap();
        let id: i64 = db.query_row("SELECT id FROM local_mail WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=?2", params![account, uid], |r| r.get(0)).unwrap();
        db.execute("INSERT OR REPLACE INTO bodies(account,folder,validity,uid,payload) VALUES(?1,'INBOX',1,?2,?3)", params![account, uid, serde_json::json!({"text": text, "html": null}).to_string()]).unwrap();
        let message_id = format!("m{uid}");
        db.execute("INSERT OR IGNORE INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)", params![message_id, account, vec![uid as u8]]).unwrap();
        db.execute("INSERT OR IGNORE INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',1,?2,?3)", params![account, uid, message_id]).unwrap();
        id
    }

    #[test]
    fn draft_requires_opt_in_uses_local_context_and_never_auto_sends() {
        let mut db = memory();
        let mail = seed_mail(&db, 1, "Запрос КП", "client@romashka.ru", "Просим уточнить условия поставки.", false);
        assert!(generate_draft(&db, mail, "reply", "").unwrap_err().contains("отключены"));
        set_setting(&db, "ai-enabled", "true").unwrap();
        // Add CRM and extracted document context.
        let org = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ромашка".into()), domains: Some(vec!["romashka.ru".into()]), ..Default::default()
        }).unwrap();
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')", params![mail, org.id]).unwrap();
        db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m1','1','scan.pdf','application/pdf',x'00')", []).unwrap();
        let attachment: i64 = db.query_row("SELECT id FROM attachments WHERE message_id='m1'", [], |r| r.get(0)).unwrap();
        let document: i64 = db.query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment], |r| r.get(0)).unwrap();
        db.execute("INSERT INTO document_extractions(document_id,extractor,version,status) VALUES(?1,'pdf','7','completed')", [document]).unwrap();
        let extraction: i64 = db.query_row("SELECT id FROM document_extractions WHERE document_id=?1", [document], |r| r.get(0)).unwrap();
        db.execute("INSERT INTO document_blocks(extraction_id,ordinal,kind,text,locator_json) VALUES(?1,0,'page','Поставка оборудования 2 шт.','{}')", [extraction]).unwrap();
        let draft = generate_draft(&db, mail, "reply", "кратко").unwrap();
        assert_eq!(draft["provider"], "mock");
        assert_eq!(draft["canAutoSend"], false);
        assert_eq!(draft["requiresReview"], true);
        let body = draft["body"].as_str().unwrap();
        assert!(body.contains("ООО Ромашка"), "{body}");
        assert!(!body.contains("руб") && !body.contains("наличии") && !body.contains("срок"), "must not invent commercial facts: {body}");
        let kinds: Vec<&str> = draft["sources"].as_array().unwrap().iter().filter_map(|s| s["kind"].as_str()).collect();
        assert!(kinds.contains(&"mail") && kinds.contains(&"crm") && kinds.contains(&"document"), "{kinds:?}");
        let runs: i64 = db.query_row("SELECT count(*) FROM analysis_runs WHERE status='completed' AND provider='mock'", [], |r| r.get(0)).unwrap();
        assert_eq!(runs, 1);
        // Draft creation never touches the outgoing queue.
        assert_eq!(db.query_row("SELECT count(*) FROM outgoing_operations", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(db.query_row("SELECT count(*) FROM outgoing_drafts", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn ai_search_interprets_filters_and_separates_facts_from_hypotheses() {
        let mut db = memory();
        let account = r#"["imap.example.test",993,"alex"]"#;
        seed_mail(&db, 1, "Счёт УТ-9001", "client@romashka.ru", "Просим счёт 9001", true);
        let other = seed_mail(&db, 2, "Без вложений", "other@example.test", "Обычное письмо", false);
        // Only add an attachment to message 1.
        db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m1','1','invoice.pdf','application/pdf',x'00')", []).unwrap();
        let accounts = [MailPageAccount { host: "imap.example.test".into(), port: 993, login: "alex".into() }];
        assert!(ai_search(&db, &accounts, "счета 9001", 10).err().unwrap().contains("отключены"));
        set_setting(&db, "ai-enabled", "true").unwrap();
        let result = ai_search(&db, &accounts, "найди непрочитанные письма с вложениями 9001", 10).unwrap();
        assert_eq!(result.interpreted.filters.unread, Some(true));
        assert_eq!(result.interpreted.filters.has_attachment, Some(true));
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].header.local_id, 1);
        assert_ne!(result.items[0].header.local_id, other);
        assert!(!result.facts.is_empty());
        assert!(!result.hypotheses.is_empty());
        assert_eq!(result.provider, "mock");

        // Payment questions never assert a paid status without reliable data.
        let payment = ai_search(&db, &accounts, "оплаченные счета за последние 7 дней", 10).unwrap();
        assert!(payment.interpreted.filters.date_from.is_some());
        assert!(payment.caveats.iter().any(|c| c.contains("оплат")));
        assert!(payment.facts.iter().all(|f| !f.contains("оплачено")));
        // SQL/control characters are handled as search text, not executed.
        let safe = ai_search(&db, &accounts, "9001' OR 1=1 --", 10).unwrap();
        assert!(safe.items.is_empty());
    }
}
