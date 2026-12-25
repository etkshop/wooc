//! Stage 3 workspace features: labels, sorting rules, templates, signatures and safe IMAP folder management.
use super::*;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

fn err(e: impl ToString) -> String {
    e.to_string()
}

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    db.execute_batch("BEGIN IMMEDIATE;").map_err(err)?;
    let result = (|| -> Result<(), String> {
        db.execute_batch(include_str!("../migrations/0018_stage3.sql"))
            .map_err(err)?;
        // Preserve existing plain-text SMTP signatures as signature records for each account.
        let mut stmt = db
            .prepare("SELECT key,payload FROM settings WHERE key GLOB 'smtp:*' AND json_valid(payload)")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(err)?;
        let mut legacy = Vec::new();
        for row in rows {
            let (key, payload) = row.map_err(err)?;
            let value: serde_json::Value = serde_json::from_str(&payload).map_err(err)?;
            if let Some(signature) = value.get("signature").and_then(|v| v.as_str()) {
                if !signature.trim().is_empty() {
                    let account = key.clone();
                    legacy.push((account, signature.to_string()));
                }
            }
        }
        for (account, signature) in legacy {
            let html = format!(
                "<div>{}</div>",
                escape_html(&signature).replace('\n', "<br>")
            );
            db.execute(
                "INSERT OR IGNORE INTO signatures(id,account,name,body_html,body_text,is_default_new,is_default_reply,is_default_forward) VALUES(?1,?2,?3,?4,?5,1,1,1)",
                params![format!("legacy:{}", account), account, "Основная подпись", html, signature],
            )
            .map_err(err)?;
        }
        db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(18)", [])
            .map_err(err)?;
        db.execute_batch("PRAGMA user_version=18;").map_err(err)?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            db.execute_batch("COMMIT;").map_err(err)?;
            Ok(db)
        }
        Err(e) => {
            let _ = db.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Conservative outgoing HTML sanitizer: scripts, embedded frames/forms, event handlers and unsafe URLs are removed.
pub(super) fn decode_attr_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '&' {
            if let Some(rel) = chars[i + 1..].iter().position(|c| *c == ';') {
                let end = i + 1 + rel;
                if rel <= 12 {
                    let entity: String = chars[i + 1..end].iter().collect();
                    let decoded = match entity.to_lowercase().as_str() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "colon" => Some(':'),
                        "tab" => Some('\t'),
                        "newline" => Some('\n'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "sol" => Some('/'),
                        "bsol" => Some('\\'),
                        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                            u32::from_str_radix(&entity[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                        }
                        _ if entity.starts_with('#') => entity[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32),
                        _ => None,
                    };
                    if let Some(ch) = decoded {
                        out.push(ch);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn find_ascii_ci(haystack: &str, start: usize, needle: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || start >= bytes.len() || bytes.len() - start < n.len() {
        return None;
    }
    (start..=bytes.len() - n.len()).find(|&i| bytes[i..i + n.len()].eq_ignore_ascii_case(n))
}

fn css_urls_safe(compact: &str) -> bool {
    let bytes = compact.as_bytes();
    let mut i = 0usize;
    while let Some(rel) = compact[i..].find("url(") {
        let start = i + rel + 4;
        let rest = &compact[start..];
        let ok = [
            "data:image/png",
            "data:image/jpeg",
            "data:image/jpg",
            "data:image/gif",
            "data:image/webp",
            "data:image/bmp",
        ]
        .iter()
        .any(|prefix| rest.starts_with(prefix));
        if !ok {
            return false;
        }
        i = start;
        if i >= bytes.len() {
            break;
        }
    }
    true
}

pub(super) fn sanitize_html(input: &str) -> String {
    const ALLOWED: &[&str] = &[
        "p", "div", "br", "span", "b", "strong", "i", "em", "u", "s", "strike", "del",
        "ins", "ul", "ol", "li", "a", "blockquote", "pre", "code", "img", "table",
        "thead", "tbody", "tfoot", "tr", "td", "th", "hr", "h1", "h2", "h3", "h4", "h5",
        "h6", "font", "center", "sub", "sup",
    ];
    const BLOCKED: &[&str] = &[
        "script", "style", "iframe", "object", "embed", "form", "meta", "link", "base",
        "svg", "math", "template", "noscript",
    ];
    const ATTRS: &[&str] = &[
        "href", "src", "alt", "title", "style", "colspan", "rowspan", "width", "height",
        "target", "rel", "align", "color", "size", "face",
    ];
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'<' {
                i += 1;
            }
            out.push_str(&input[start..i]);
            continue;
        }
        if input[i..].starts_with("<!--") {
            if let Some(end) = input[i + 4..].find("-->") {
                i += 4 + end + 3;
            } else {
                break;
            }
            continue;
        }
        let tag_end = match input[i..].find('>') {
            Some(end) => i + end,
            None => break,
        };
        let raw = &input[i + 1..tag_end];
        let trimmed = raw.trim_start();
        let closing = trimmed.starts_with('/');
        let name_start = if closing { 1 } else { 0 };
        let name: String = trimmed[name_start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
            .collect::<String>()
            .to_lowercase();
        if !closing && BLOCKED.contains(&name.as_str()) {
            let closing_marker = format!("</{}", name);
            if let Some(pos) = find_ascii_ci(input, tag_end, &closing_marker) {
                let after = pos + closing_marker.len();
                if let Some(close_end) = input[after..].find('>') {
                    i = after + close_end + 1;
                } else {
                    i = bytes.len();
                }
            } else if name == "script" || name == "style" || name == "svg" || name == "math" || name == "template" || name == "noscript" {
                i = bytes.len();
            } else {
                i = tag_end + 1;
            }
            continue;
        }
        if !ALLOWED.contains(&name.as_str()) {
            i = tag_end + 1;
            continue;
        }
        if closing {
            if !matches!(name.as_str(), "br" | "img" | "hr") {
                out.push_str(&format!("</{}>", name));
            }
            i = tag_end + 1;
            continue;
        }
        let mut rest = trimmed[name_start + name.len()..].trim();
        let mut attrs = String::new();
        loop {
            rest = rest.trim_start();
            if rest.is_empty() || rest == "/" {
                break;
            }
            let attr_name: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '=' && *c != '/')
                .collect();
            if attr_name.is_empty() {
                break;
            }
            rest = &rest[attr_name.len()..];
            rest = rest.trim_start();
            let mut value = String::new();
            let mut has_value = false;
            if let Some(after_eq) = rest.strip_prefix('=') {
                has_value = true;
                rest = after_eq.trim_start();
                if rest.starts_with('"') || rest.starts_with('\'') {
                    let quote = rest.chars().next().unwrap();
                    rest = &rest[1..];
                    if let Some(end) = rest.find(quote) {
                        value = rest[..end].to_string();
                        rest = &rest[end + 1..];
                    } else {
                        value = rest.to_string();
                        rest = "";
                    }
                } else {
                    let end = rest
                        .find(|c: char| c.is_whitespace() || c == '>')
                        .unwrap_or(rest.len());
                    value = rest[..end].to_string();
                    rest = &rest[end..];
                }
            }
            let lname = attr_name.to_lowercase();
            if !ATTRS.contains(&lname.as_str()) {
                continue;
            }
            let decoded_value = decode_attr_entities(&value);
            let decoded = decoded_value.to_lowercase();
            let compact: String = decoded
                .chars()
                .filter(|c| !c.is_whitespace() && !c.is_control())
                .collect();
            let scheme_ok = match lname.as_str() {
                "href" => {
                    compact.starts_with("http://")
                        || compact.starts_with("https://")
                        || compact.starts_with("mailto:")
                        || compact.starts_with("tel:")
                        || compact.starts_with('#')
                        || compact.starts_with('/')
                }
                "src" => {
                    compact.starts_with("cid:")
                        || compact.starts_with("data:image/png")
                        || compact.starts_with("data:image/jpeg")
                        || compact.starts_with("data:image/jpg")
                        || compact.starts_with("data:image/gif")
                        || compact.starts_with("data:image/webp")
                        || compact.starts_with("data:image/bmp")
                }
                _ => true,
            };
            let style_ok = lname != "style"
                || !(compact.contains("expression(")
                    || compact.contains("javascript:")
                    || compact.contains("@import")
                    || compact.contains("behavior:")
                    || !css_urls_safe(&compact));
            if scheme_ok && style_ok {
                if has_value {
                    let safe_value = decoded_value
                        .replace('&', "&amp;")
                        .replace('"', "&quot;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    attrs.push_str(&format!(" {}=\"{}\"", lname, safe_value));
                } else {
                    attrs.push_str(&format!(" {}", lname));
                }
            }
        }
        out.push('<');
        out.push_str(&name);
        out.push_str(&attrs);
        out.push('>');
        i = tag_end + 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Label {
    pub id: i64,
    pub name: String,
    pub color: String,
}

pub(super) const URGENT_LABEL_NAME: &str = "Срочно";
pub(super) const URGENT_LABEL_COLOR: &str = "#dc2626";

fn is_urgent_label_name(name: &str) -> bool {
    name.trim().to_lowercase() == URGENT_LABEL_NAME.to_lowercase()
}

#[derive(Serialize)]
pub(super) struct LabelMailCount {
    pub label_id: i64,
    pub count: i64,
}

fn label_color_valid(color: &str) -> bool {
    let c = color.trim();
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

fn label_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Label> {
    Ok(Label {
        id: row.get(0)?,
        name: row.get(1)?,
        color: row.get(2)?,
    })
}

fn list_labels_in_db(db: &Connection) -> Result<Vec<Label>, String> {
    let mut stmt = db
        .prepare("SELECT id,name,color FROM labels ORDER BY barabachka_lower(name),id")
        .map_err(err)?;
    let rows = stmt.query_map([], label_from_row).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn list_labels(app_handle: tauri::AppHandle) -> Result<Vec<Label>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_labels_in_db(&db)
}

fn save_label_in_db(
    db: &Connection,
    id: Option<i64>,
    name: &str,
    color: &str,
) -> Result<Label, String> {
    let mut name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("Название метки должно быть от 1 до 80 символов".into());
    }
    let urgent = is_urgent_label_name(&name);
    if urgent {
        name = URGENT_LABEL_NAME.to_string();
    }
    let color = if urgent {
        URGENT_LABEL_COLOR.to_string()
    } else if color.trim().is_empty() {
        "#5271ff".to_string()
    } else {
        color.trim().to_string()
    };
    if !label_color_valid(&color) {
        return Err("Некорректный цвет метки".into());
    }
    if let Some(id) = id {
        let existing: Option<String> = db
            .query_row("SELECT name FROM labels WHERE id=?1", [id], |r| r.get(0))
            .optional()
            .map_err(err)?;
        let Some(existing) = existing else {
            return Err("Метка не найдена".into());
        };
        if is_urgent_label_name(&existing) && !urgent {
            return Err("Системную метку «Срочно» нельзя переименовать".into());
        }
        if !is_urgent_label_name(&existing) && urgent {
            return Err("Название «Срочно» зарезервировано для системной метки".into());
        }
    }
    let duplicate: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM labels WHERE barabachka_lower(name)=barabachka_lower(?1) AND id<>coalesce(?2,-1))",
            params![name, id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if duplicate {
        return Err("Метка с таким названием уже существует".into());
    }
    if let Some(id) = id {
        let changed = db
            .execute(
                "UPDATE labels SET name=?2,color=?3,updated_at=unixepoch() WHERE id=?1",
                params![id, name, color],
            )
            .map_err(|e| {
                if e.to_string().contains("UNIQUE") {
                    "Метка с таким названием уже существует".to_string()
                } else {
                    e.to_string()
                }
            })?;
        if changed == 0 {
            return Err("Метка не найдена".into());
        }
        return db
            .query_row(
                "SELECT id,name,color FROM labels WHERE id=?1",
                [id],
                label_from_row,
            )
            .map_err(err);
    }
    db.execute(
        "INSERT INTO labels(name,color) VALUES(?1,?2)",
        params![name, color],
    )
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            "Метка с таким названием уже существует".to_string()
        } else {
            e.to_string()
        }
    })?;
    let id = db.last_insert_rowid();
    db.query_row(
        "SELECT id,name,color FROM labels WHERE id=?1",
        [id],
        label_from_row,
    )
    .map_err(err)
}

#[tauri::command(async)]
pub(super) fn save_label(
    id: Option<i64>,
    name: String,
    color: String,
    app_handle: tauri::AppHandle,
) -> Result<Label, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let label = save_label_in_db(&db, id, &name, &color)?;
    let _ = app_handle.emit("labels-changed", Vec::<i64>::new());
    Ok(label)
}

fn ensure_urgent_label_in_db(db: &Connection) -> Result<Label, String> {
    let existing: Option<Label> = db
        .query_row(
            "SELECT id,name,color FROM labels WHERE barabachka_lower(name)=barabachka_lower(?1) ORDER BY id LIMIT 1",
            [URGENT_LABEL_NAME],
            label_from_row,
        )
        .optional()
        .map_err(err)?;
    if let Some(label) = existing {
        if label.name != URGENT_LABEL_NAME || label.color != URGENT_LABEL_COLOR {
            db.execute(
                "UPDATE labels SET name=?2,color=?3,updated_at=unixepoch() WHERE id=?1",
                params![label.id, URGENT_LABEL_NAME, URGENT_LABEL_COLOR],
            )
            .map_err(err)?;
        }
        return Ok(Label {
            id: label.id,
            name: URGENT_LABEL_NAME.to_string(),
            color: URGENT_LABEL_COLOR.to_string(),
        });
    }
    db.execute(
        "INSERT OR IGNORE INTO labels(name,color) VALUES(?1,?2)",
        params![URGENT_LABEL_NAME, URGENT_LABEL_COLOR],
    )
    .map_err(err)?;
    db.query_row(
        "SELECT id,name,color FROM labels WHERE barabachka_lower(name)=barabachka_lower(?1) ORDER BY id LIMIT 1",
        [URGENT_LABEL_NAME],
        label_from_row,
    )
    .map_err(err)
}

#[tauri::command(async)]
pub(super) fn ensure_urgent_label(app_handle: tauri::AppHandle) -> Result<Label, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let label = ensure_urgent_label_in_db(&db)?;
    let _ = app_handle.emit("labels-changed", Vec::<i64>::new());
    Ok(label)
}

fn delete_label_in_db(db: &Connection, id: i64) -> Result<Vec<i64>, String> {
    let name: Option<String> = db
        .query_row("SELECT name FROM labels WHERE id=?1", [id], |r| r.get(0))
        .optional()
        .map_err(err)?;
    let Some(name) = name else {
        return Err("Метка не найдена".into());
    };
    if is_urgent_label_name(&name) {
        return Err("Системную метку «Срочно» нельзя удалить".into());
    }
    let mut stmt = db
        .prepare("SELECT mail_id FROM mail_labels WHERE label_id=?1")
        .map_err(err)?;
    let mail_ids = stmt
        .query_map([id], |r| r.get::<_, i64>(0))
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    db.execute("DELETE FROM labels WHERE id=?1", [id])
        .map_err(err)?;
    Ok(mail_ids)
}

#[tauri::command(async)]
pub(super) fn delete_label(id: i64, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mail_ids = delete_label_in_db(&db, id)?;
    let _ = app_handle.emit("labels-changed", &mail_ids);
    Ok(())
}

fn label_mail_counts_in_db(db: &Connection) -> Result<Vec<LabelMailCount>, String> {
    let mut stmt = db
        .prepare("SELECT l.id,count(ml.mail_id) FROM labels l LEFT JOIN mail_labels ml ON ml.label_id=l.id GROUP BY l.id ORDER BY l.id")
        .map_err(err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(LabelMailCount {
                label_id: r.get(0)?,
                count: r.get(1)?,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn label_mail_counts(
    app_handle: tauri::AppHandle,
) -> Result<Vec<LabelMailCount>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    label_mail_counts_in_db(&db)
}

#[derive(Serialize)]
pub(super) struct MailLabelGroup {
    pub mail_id: i64,
    pub labels: Vec<Label>,
    pub manager_name: Option<String>,
}

fn labels_for_mails_in_db(
    db: &Connection,
    mail_ids: Vec<i64>,
) -> Result<Vec<MailLabelGroup>, String> {
    let ids: Vec<i64> = mail_ids.into_iter().take(2000).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let json = serde_json::to_string(&ids).map_err(err)?;
    let mut stmt = db
        .prepare("SELECT ml.mail_id,l.id,l.name,l.color FROM mail_labels ml JOIN labels l ON l.id=ml.label_id WHERE ml.mail_id IN (SELECT value FROM json_each(?1)) ORDER BY l.name")
        .map_err(err)?;
    let rows = stmt
        .query_map([json], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                Label {
                    id: r.get(1)?,
                    name: r.get(2)?,
                    color: r.get(3)?,
                },
            ))
        })
        .map_err(err)?;
    let mut map: std::collections::BTreeMap<i64, Vec<Label>> = std::collections::BTreeMap::new();
    for row in rows {
        let (mail_id, label) = row.map_err(err)?;
        map.entry(mail_id).or_default().push(label);
    }
    Ok(map
        .into_iter()
        .map(|(mail_id, labels)| MailLabelGroup { mail_id, labels, manager_name: None })
        .collect())
}

#[tauri::command(async)]
pub(super) fn labels_for_mails(
    mail_ids: Vec<i64>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<MailLabelGroup>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut groups: std::collections::BTreeMap<i64, MailLabelGroup> =
        labels_for_mails_in_db(&db, mail_ids.clone())?.into_iter().map(|g| (g.mail_id, g)).collect();
    for (mail_id, name) in mail_manager_names(&db, &mail_ids)? {
        groups.entry(mail_id).or_insert_with(|| MailLabelGroup { mail_id, labels: Vec::new(), manager_name: None }).manager_name = Some(name);
    }
    Ok(groups.into_values().collect())
}

/// Resolve display metadata from existing local CRM links. Already assigned mail
/// uses its persisted organization; no assignment rules are run on a UI read.
pub(super) fn mail_manager_names(db: &Connection, mail_ids: &[i64]) -> Result<std::collections::BTreeMap<i64, String>, String> {
    if mail_ids.is_empty() { return Ok(std::collections::BTreeMap::new()); }
    let ids: Vec<i64> = mail_ids.iter().copied().take(2000).collect();
    let json = serde_json::to_string(&ids).map_err(err)?;
    let mut stmt = db.prepare(
        "WITH requested AS (SELECT value AS id FROM json_each(?1)),
         direct AS (
            SELECT lo.local_id AS mail_id,lo.organization_id
            FROM requested r JOIN crm_verified_mail_links lo ON lo.local_id=r.id
            JOIN organizations o ON o.id=lo.organization_id AND o.archived_at IS NULL AND o.merged_into_id IS NULL
         ), sender_addresses AS (
            SELECT h.id AS mail_id,lower(trim(json_extract(h.payload,'$.address'))) AS email
            FROM requested r JOIN local_headers h ON h.id=r.id
            WHERE NOT EXISTS(SELECT 1 FROM direct d WHERE d.mail_id=r.id)
         ), linked AS (
            SELECT mail_id,organization_id FROM direct
            UNION
            SELECT a.mail_id,oc.organization_id FROM sender_addresses a
            JOIN crm_contact_emails e ON e.normalized=a.email
            JOIN contacts c ON c.id=e.contact_id AND c.archived_at IS NULL AND c.merged_into_id IS NULL
            JOIN crm_verified_contact_links oc ON oc.contact_id=c.id
            UNION
            SELECT a.mail_id,oc.organization_id FROM sender_addresses a
            JOIN contacts c ON lower(trim(c.email))=a.email AND c.archived_at IS NULL AND c.merged_into_id IS NULL
            JOIN crm_verified_contact_links oc ON oc.contact_id=c.id WHERE a.email<>''
         ), unique_org AS (
            SELECT l.mail_id,min(o.id) AS organization_id FROM linked l JOIN organizations o
            ON o.id=l.organization_id AND o.archived_at IS NULL AND o.merged_into_id IS NULL
            WHERE NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id)
            GROUP BY l.mail_id HAVING count(*)=1
         )
         SELECT u.mail_id,m.name FROM unique_org u JOIN organizations o ON o.id=u.organization_id
         LEFT JOIN crm_assignment_state s ON s.local_mail_id=u.mail_id AND s.organization_id=u.organization_id
           AND EXISTS(SELECT 1 FROM direct d WHERE d.mail_id=u.mail_id AND d.organization_id=u.organization_id)
           AND NOT EXISTS(SELECT 1 FROM crm_assignment_pending p WHERE p.local_mail_id=u.mail_id)
         JOIN crm_managers m ON m.id=coalesce(s.manager_id,o.manager_id) AND m.active=1"
    ).map_err(err)?;
    let rows = stmt.query_map([json], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(err)?;
    rows.collect::<Result<std::collections::BTreeMap<_, _>, _>>().map_err(err)
}

fn set_mail_labels_in_db(
    db: &mut Connection,
    mail_ids: &[i64],
    add: &[i64],
    remove: &[i64],
) -> Result<(), String> {
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    for mail_id in mail_ids {
        for label_id in add {
            tx.execute(
                "INSERT OR IGNORE INTO mail_labels(mail_id,label_id) SELECT l.id,lb.id FROM local_mail l, labels lb WHERE l.id=?1 AND lb.id=?2",
                params![mail_id, label_id],
            )
            .map_err(err)?;
        }
        for label_id in remove {
            tx.execute(
                "DELETE FROM mail_labels WHERE mail_id=?1 AND label_id=?2",
                params![mail_id, label_id],
            )
            .map_err(err)?;
        }
        if !add.is_empty() || !remove.is_empty() {
            tx.execute(
                "UPDATE local_mail SET revision=revision+1 WHERE id=?1",
                [mail_id],
            )
            .map_err(err)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(())
}

#[tauri::command(async)]
pub(super) fn set_mail_labels(
    mail_ids: Vec<i64>,
    add: Vec<i64>,
    remove: Vec<i64>,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    set_mail_labels_in_db(&mut db, &mail_ids, &add, &remove)?;
    let _ = app_handle.emit("labels-changed", &mail_ids);
    Ok(())
}

// ---------------------------------------------------------------------------
// Templates and quick replies
// ---------------------------------------------------------------------------
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct MailTemplate {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body_text: String,
    #[serde(default)]
    pub body_html: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub favorite: bool,
}

impl MailTemplate {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            subject: row.get(2)?,
            body_text: row.get(3)?,
            body_html: row.get(4)?,
            category: row.get(5)?,
            favorite: row.get::<_, i64>(6)? != 0,
        })
    }
}

fn list_templates_in_db(db: &Connection) -> Result<Vec<MailTemplate>, String> {
    let mut stmt = db
        .prepare("SELECT id,name,subject,body_text,body_html,category,favorite FROM templates ORDER BY favorite DESC, barabachka_lower(category), barabachka_lower(name)")
        .map_err(err)?;
    let rows = stmt.query_map([], MailTemplate::from_row).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn list_templates(app_handle: tauri::AppHandle) -> Result<Vec<MailTemplate>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_templates_in_db(&db)
}

fn save_template_in_db(
    db: &Connection,
    template: MailTemplate,
) -> Result<MailTemplate, String> {
    let name = template.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 120 {
        return Err("Название шаблона должно быть от 1 до 120 символов".into());
    }
    let id = if template.id.trim().is_empty() {
        crypto_id()
    } else {
        template.id.trim().to_string()
    };
    let body_html = sanitize_html(&template.body_html);
    db.execute(
        "INSERT INTO templates(id,name,subject,body_text,body_html,category,favorite,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,unixepoch()) ON CONFLICT(id) DO UPDATE SET name=excluded.name,subject=excluded.subject,body_text=excluded.body_text,body_html=excluded.body_html,category=excluded.category,favorite=excluded.favorite,updated_at=excluded.updated_at",
        params![
            id,
            name,
            template.subject,
            template.body_text,
            body_html,
            template.category.trim(),
            if template.favorite { 1 } else { 0 }
        ],
    )
    .map_err(err)?;
    db.query_row(
        "SELECT id,name,subject,body_text,body_html,category,favorite FROM templates WHERE id=?1",
        [&id],
        MailTemplate::from_row,
    )
    .map_err(err)
}

#[tauri::command(async)]
pub(super) fn save_template(
    template: MailTemplate,
    app_handle: tauri::AppHandle,
) -> Result<MailTemplate, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    save_template_in_db(&db, template)
}

fn crypto_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("t-{:x}-{:x}", std::process::id(), nanos)
}

// ---------------------------------------------------------------------------
// Signatures
// ---------------------------------------------------------------------------
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct Signature {
    pub id: String,
    pub account: String,
    pub name: String,
    #[serde(default)]
    pub body_html: String,
    #[serde(default)]
    pub body_text: String,
    #[serde(default)]
    pub is_default_new: bool,
    #[serde(default)]
    pub is_default_reply: bool,
    #[serde(default)]
    pub is_default_forward: bool,
}

impl Signature {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            account: row.get(1)?,
            name: row.get(2)?,
            body_html: row.get(3)?,
            body_text: row.get(4)?,
            is_default_new: row.get::<_, i64>(5)? != 0,
            is_default_reply: row.get::<_, i64>(6)? != 0,
            is_default_forward: row.get::<_, i64>(7)? != 0,
        })
    }
}

fn list_signatures_in_db(
    db: &Connection,
    account: Option<String>,
) -> Result<Vec<Signature>, String> {
    let mut stmt = db
        .prepare("SELECT id,account,name,body_html,body_text,is_default_new,is_default_reply,is_default_forward FROM signatures WHERE (?1 IS NULL OR account=?1) ORDER BY account, barabachka_lower(name), id")
        .map_err(err)?;
    let rows = stmt
        .query_map([account], Signature::from_row)
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn list_signatures(
    account: Option<String>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<Signature>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_signatures_in_db(&db, account)
}

fn save_signature_in_db(
    db: &mut Connection,
    signature: Signature,
) -> Result<Signature, String> {
    let account = signature.account.trim().to_string();
    if account.is_empty() {
        return Err("Аккаунт подписи не указан".into());
    }
    let name = signature.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 120 {
        return Err("Название подписи должно быть от 1 до 120 символов".into());
    }
    let id = if signature.id.trim().is_empty() {
        crypto_id()
    } else {
        signature.id.trim().to_string()
    };
    let html = sanitize_html(&signature.body_html);
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    if signature.is_default_new {
        tx.execute("UPDATE signatures SET is_default_new=0 WHERE account=?1", [&account]).map_err(err)?;
    }
    if signature.is_default_reply {
        tx.execute("UPDATE signatures SET is_default_reply=0 WHERE account=?1", [&account]).map_err(err)?;
    }
    if signature.is_default_forward {
        tx.execute("UPDATE signatures SET is_default_forward=0 WHERE account=?1", [&account]).map_err(err)?;
    }
    tx.execute(
        "INSERT INTO signatures(id,account,name,body_html,body_text,is_default_new,is_default_reply,is_default_forward,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,unixepoch()) ON CONFLICT(id) DO UPDATE SET account=excluded.account,name=excluded.name,body_html=excluded.body_html,body_text=excluded.body_text,is_default_new=excluded.is_default_new,is_default_reply=excluded.is_default_reply,is_default_forward=excluded.is_default_forward,updated_at=excluded.updated_at",
        params![
            id,
            account,
            name,
            html,
            signature.body_text,
            signature.is_default_new as i64,
            signature.is_default_reply as i64,
            signature.is_default_forward as i64
        ],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    db.query_row(
        "SELECT id,account,name,body_html,body_text,is_default_new,is_default_reply,is_default_forward FROM signatures WHERE id=?1",
        [&id],
        Signature::from_row,
    )
    .map_err(err)
}

#[tauri::command(async)]
pub(super) fn save_signature(
    signature: Signature,
    app_handle: tauri::AppHandle,
) -> Result<Signature, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    save_signature_in_db(&mut db, signature)
}

#[tauri::command(async)]
pub(super) fn delete_signature(id: String, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute("DELETE FROM signatures WHERE id=?1", [id])
        .map_err(err)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Rule engine
// ---------------------------------------------------------------------------
#[derive(Clone, Serialize, Deserialize, Debug)]
pub(super) struct RuleCondition {
    pub field: String,
    pub operator: String,
    pub value: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub(super) struct RuleAction {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(super) struct MailRule {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    #[serde(default = "rule_true")]
    pub enabled: bool,
    #[serde(default = "rule_priority")]
    pub priority: i64,
    #[serde(default)]
    pub stop: bool,
    #[serde(default = "rule_match_mode")]
    pub match_mode: String,
    #[serde(default)]
    pub conditions: Vec<RuleCondition>,
    #[serde(default)]
    pub actions: Vec<RuleAction>,
}
fn rule_true() -> bool {
    true
}
fn rule_priority() -> i64 {
    100
}
fn rule_match_mode() -> String {
    "all".into()
}

const RULE_FIELDS: [&str; 11] = [
    "sender",
    "sender_email",
    "sender_domain",
    "recipient",
    "subject",
    "body",
    "has_attachment",
    "attachment_name",
    "attachment_ext",
    "account",
    "folder",
];
const RULE_OPERATORS: [&str; 6] = [
    "contains",
    "not_contains",
    "equals",
    "not_equals",
    "starts_with",
    "ends_with",
];

pub(super) fn forbidden_rule_target(target: &str) -> bool {
    let t = target.trim().to_lowercase();
    t.is_empty()
        || target.contains(['\0', '\r', '\n'])
        || t.split(['/', '\\', '.']).any(|part| {
            matches!(
                part.trim(),
                "trash"
                    | "deleted"
                    | "deleted items"
                    | "корзина"
                    | "удаленные"
                    | "удалённые"
                    | "archive"
                    | "архив"
            )
        })
}

fn validate_rule(rule: &MailRule) -> Result<(), String> {
    if rule.name.trim().is_empty() || rule.name.chars().count() > 120 {
        return Err("Название правила должно быть от 1 до 120 символов".into());
    }
    if !matches!(rule.match_mode.as_str(), "all" | "any") {
        return Err("Некорректный режим совпадения".into());
    }
    if rule.conditions.is_empty() {
        return Err("Добавьте хотя бы одно условие".into());
    }
    for c in &rule.conditions {
        if !RULE_FIELDS.contains(&c.field.as_str()) {
            return Err(format!("Неизвестное условие: {}", c.field));
        }
        if !RULE_OPERATORS.contains(&c.operator.as_str()) {
            return Err(format!("Неизвестный оператор: {}", c.operator));
        }
    }
    if rule.actions.is_empty() {
        return Err("Добавьте хотя бы одно действие".into());
    }
    for a in &rule.actions {
        match a.kind.as_str() {
            "move" => {
                if forbidden_rule_target(&a.value) {
                    return Err("Удаление и архивирование запрещены в правилах".into());
                }
            }
            "label" => {
                if a.value.trim().is_empty() {
                    return Err("Укажите название или ID метки".into());
                }
            }
            "read" | "unread" | "star" | "unstar" => {}
            "delete" | "trash" | "archive" => {
                return Err("Удаление и архивирование запрещены в правилах".into())
            }
            other => return Err(format!("Неизвестное действие: {}", other)),
        }
    }
    Ok(())
}

impl MailRule {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let conditions: String = row.get(5)?;
        let actions: String = row.get(6)?;
        Ok(Self {
            id: Some(row.get(0)?),
            name: row.get(1)?,
            enabled: row.get::<_, i64>(2)? != 0,
            priority: row.get(3)?,
            stop: row.get::<_, i64>(4)? != 0,
            match_mode: {
                let mode: String = row.get(7)?;
                mode
            },
            conditions: serde_json::from_str(&conditions).unwrap_or_default(),
            actions: serde_json::from_str(&actions).unwrap_or_default(),
        })
    }
}

fn list_rules_in_db(db: &Connection) -> Result<Vec<MailRule>, String> {
    let mut stmt = db
        .prepare("SELECT id,name,enabled,priority,stop,conditions,actions,match_mode FROM mail_rules ORDER BY priority,id")
        .map_err(err)?;
    let rows = stmt.query_map([], MailRule::from_row).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn list_rules(app_handle: tauri::AppHandle) -> Result<Vec<MailRule>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_rules_in_db(&db)
}

fn save_rule_in_db(db: &Connection, rule: &MailRule) -> Result<MailRule, String> {
    validate_rule(rule)?;
    let conditions = serde_json::to_string(&rule.conditions).map_err(err)?;
    let actions = serde_json::to_string(&rule.actions).map_err(err)?;
    let id = if let Some(id) = rule.id {
        db.execute(
            "UPDATE mail_rules SET name=?2,enabled=?3,priority=?4,stop=?5,match_mode=?6,conditions=?7,actions=?8,updated_at=unixepoch() WHERE id=?1",
            params![
                id,
                rule.name.trim(),
                rule.enabled as i64,
                rule.priority,
                rule.stop as i64,
                rule.match_mode,
                conditions,
                actions
            ],
        )
        .map_err(err)?;
        // A changed rule may be applied again to previously processed mail.
        db.execute("DELETE FROM mail_rule_runs WHERE rule_id=?1", [id])
            .map_err(err)?;
        id
    } else {
        db.execute(
            "INSERT INTO mail_rules(name,enabled,priority,stop,match_mode,conditions,actions) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                rule.name.trim(),
                rule.enabled as i64,
                rule.priority,
                rule.stop as i64,
                rule.match_mode,
                conditions,
                actions
            ],
        )
        .map_err(err)?;
        db.last_insert_rowid()
    };
    db.query_row(
        "SELECT id,name,enabled,priority,stop,conditions,actions,match_mode FROM mail_rules WHERE id=?1",
        [id],
        MailRule::from_row,
    )
    .map_err(err)
}

#[tauri::command(async)]
pub(super) fn save_rule(
    rule: MailRule,
    app_handle: tauri::AppHandle,
) -> Result<MailRule, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    save_rule_in_db(&db, &rule)
}

#[tauri::command(async)]
pub(super) fn delete_rule(id: i64, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    db.execute("DELETE FROM mail_rules WHERE id=?1", [id])
        .map_err(err)?;
    Ok(())
}

struct MailCtx {
    id: i64,
    account_key: String,
    account_login: String,
    folder: String,
    sender: String,
    address: String,
    to: Vec<String>,
    cc: Vec<String>,
    reply_to: Vec<String>,
    subject: String,
    starred: bool,
    body: Option<String>,
    has_attachment: bool,
    attachment_names: Vec<String>,
    attachment_exts: Vec<String>,
    header: Incoming,
}

fn mail_ctx(db: &Connection, mail_id: i64) -> Result<Option<MailCtx>, String> {
    let row: Option<(String, String, String, String, i64, Option<String>)> = db
        .query_row(
            "SELECT h.account,h.payload,h.local_folder,h.folder,l.unread,(SELECT payload FROM bodies b WHERE b.account=h.account AND b.folder=h.folder AND b.validity=h.validity AND b.uid=h.uid) FROM local_headers h JOIN local_mail l ON l.id=h.id WHERE h.id=?1",
            [mail_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()
        .map_err(err)?;
    let Some((account_key, payload, folder, physical_folder, _unread, body_payload)) = row else {
        return Ok(None);
    };
    let mut header: Incoming = serde_json::from_str(&payload).map_err(err)?;
    header.account = account_key.clone();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap_or_default();
    let strings = |key: &str| -> Vec<String> {
        value
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let account_login = serde_json::from_str::<Vec<serde_json::Value>>(&account_key)
        .ok()
        .and_then(|v| v.get(2).and_then(|x| x.as_str().map(str::to_owned)))
        .unwrap_or_default();
    let mut attachment_names: Vec<String> = Vec::new();
    let mut attachment_mimes: Vec<String> = Vec::new();
    {
        let mut stmt = db
            .prepare("SELECT a.filename,a.mime_type FROM mail_locations ml JOIN attachments a ON a.message_id=ml.message_id WHERE ml.account=?1 AND ml.folder=?2 AND ml.validity=?3 AND ml.uid=?4")
            .map_err(err)?;
        let rows = stmt
            .query_map(
                params![account_key, physical_folder, header.validity, header.uid],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .map_err(err)?;
        for row in rows {
            let (name, mime) = row.map_err(err)?;
            attachment_names.push(name);
            attachment_mimes.push(mime);
        }
    }
    {
        let mut stmt = db
            .prepare("SELECT coalesce(filename,''),mime_type FROM remote_mime_parts WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND is_attachment=1")
            .map_err(err)?;
        let rows = stmt
            .query_map(
                params![account_key, physical_folder, header.validity, header.uid],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .map_err(err)?;
        for row in rows {
            let (name, mime) = row.map_err(err)?;
            if !attachment_names.iter().any(|existing| existing == &name) && !name.is_empty() {
                attachment_names.push(name);
            }
            attachment_mimes.push(mime);
        }
    }
    let attachment_exts: Vec<String> = attachment_names
        .iter()
        .filter_map(|name| {
            name.rsplit_once('.')
                .map(|(_, ext)| ext.to_lowercase())
        })
        .collect();
    let has_attachment = !attachment_names.is_empty();
    let body = body_payload.and_then(|raw| {
        serde_json::from_str::<MailBody>(&raw)
            .map(|b| b.text)
            .ok()
    });
    Ok(Some(MailCtx {
        id: mail_id,
        account_key,
        account_login,
        folder,
        sender: value
            .get("sender")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        address: value
            .get("address")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        to: strings("to"),
        cc: strings("cc"),
        reply_to: strings("reply_to"),
        subject: value
            .get("subject")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        starred: value
            .get("starred")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        body,
        has_attachment,
        attachment_names,
        attachment_exts,
        header,
    }))
}

enum ConditionOutcome {
    True,
    False,
    NeedsBody,
}

fn compare_text(text: &str, operator: &str, value: &str) -> bool {
    let hay = text.to_lowercase();
    let needle = value.to_lowercase();
    match operator {
        "contains" => hay.contains(&needle),
        "not_contains" => !hay.contains(&needle),
        "equals" => hay == needle,
        "not_equals" => hay != needle,
        "starts_with" => hay.starts_with(&needle),
        "ends_with" => hay.ends_with(&needle),
        _ => false,
    }
}

fn eval_condition(ctx: &MailCtx, condition: &RuleCondition) -> ConditionOutcome {
    let value = condition.value.trim();
    if condition.field == "body" {
        let Some(body) = &ctx.body else {
            return ConditionOutcome::NeedsBody;
        };
        return if compare_text(body, &condition.operator, value) {
            ConditionOutcome::True
        } else {
            ConditionOutcome::False
        };
    }
    let text = match condition.field.as_str() {
        "sender" => ctx.sender.clone(),
        "sender_email" => ctx.address.clone(),
        "sender_domain" => ctx
            .address
            .rsplit_once('@')
            .map(|(_, d)| d.to_string())
            .unwrap_or_default(),
        "recipient" => {
            let mut all = ctx.to.clone();
            all.extend(ctx.cc.clone());
            all.extend(ctx.reply_to.clone());
            all.join(", ")
        }
        "subject" => ctx.subject.clone(),
        "has_attachment" => ctx.has_attachment.to_string(),
        "attachment_name" => ctx.attachment_names.join(", "),
        "attachment_ext" => ctx.attachment_exts.join(", "),
        "account" => ctx.account_login.clone(),
        "folder" => ctx.folder.clone(),
        _ => String::new(),
    };
    if compare_text(&text, &condition.operator, value) {
        ConditionOutcome::True
    } else {
        ConditionOutcome::False
    }
}

/// None = needs body, Some(bool) = evaluated result.
fn rule_matches(ctx: &MailCtx, rule: &MailRule) -> Option<bool> {
    let any = rule.match_mode == "any";
    let mut saw_body = false;
    let mut matched_any = false;
    for condition in &rule.conditions {
        match eval_condition(ctx, condition) {
            ConditionOutcome::NeedsBody => saw_body = true,
            ConditionOutcome::True => {
                matched_any = true;
                if any {
                    return Some(true);
                }
            }
            ConditionOutcome::False => {
                if !any {
                    // A later body condition could not rescue an "all" rule.
                    return Some(false);
                }
            }
        }
    }
    if saw_body && !any {
        return None;
    }
    if any {
        if matched_any {
            Some(true)
        } else if saw_body {
            None
        } else {
            Some(false)
        }
    } else {
        Some(true)
    }
}

struct ApplyResult {
    moved: Option<Incoming>,
    changed: bool,
}

fn apply_rule_actions(
    db: &mut Connection,
    ctx: &MailCtx,
    rule: &MailRule,
) -> Result<ApplyResult, String> {
    let mut changed = false;
    let mut moved: Option<Incoming> = None;
    for action in &rule.actions {
        match action.kind.as_str() {
            "move" => {
                let target = action.value.trim().to_string();
                if forbidden_rule_target(&target) {
                    return Err("Удаление и архивирование запрещены в правилах".into());
                }
                if ctx.folder != target {
                    let item = local::enqueue(db, ctx.id, &target)?;
                    moved = Some(item);
                    changed = true;
                }
            }
            "label" => {
                let value = action.value.trim();
                if value.is_empty() {
                    continue;
                }
                let label_id: Option<i64> = if let Ok(id) = value.parse::<i64>() {
                    db.query_row("SELECT id FROM labels WHERE id=?1", [id], |r| r.get(0))
                        .optional()
                        .map_err(err)?
                } else {
                    let existing: Option<i64> = db
                        .query_row(
                            "SELECT id FROM labels WHERE name=?1 COLLATE NOCASE",
                            [value],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(err)?;
                    if let Some(id) = existing {
                        Some(id)
                    } else {
                        db.execute(
                            "INSERT INTO labels(name,color) VALUES(?1,'#5271ff')",
                            [value],
                        )
                        .map_err(err)?;
                        Some(db.last_insert_rowid())
                    }
                };
                if let Some(label_id) = label_id {
                    let inserted = db
                        .execute(
                            "INSERT OR IGNORE INTO mail_labels(mail_id,label_id) VALUES(?1,?2)",
                            params![ctx.id, label_id],
                        )
                        .map_err(err)?;
                    if inserted > 0 {
                        changed = true;
                    }
                }
            }
            "read" | "unread" => {
                let unread = action.kind == "unread";
                if ctx.header.unread != unread {
                    db.execute(
                        "UPDATE headers SET payload=json_set(payload,'$.unread',json(?4)) WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?5",
                        params![
                            ctx.account_key,
                            ctx.header.folder,
                            ctx.header.validity,
                            if unread { "true" } else { "false" },
                            ctx.header.uid
                        ],
                    )
                    .map_err(err)?;
                    changed = true;
                }
            }
            "star" | "unstar" => {
                let starred = action.kind == "star";
                if ctx.starred != starred {
                    db.execute(
                        "UPDATE headers SET payload=json_set(payload,'$.starred',json(?4)) WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?5",
                        params![
                            ctx.account_key,
                            ctx.header.folder,
                            ctx.header.validity,
                            if starred { "true" } else { "false" },
                            ctx.header.uid
                        ],
                    )
                    .map_err(err)?;
                    changed = true;
                }
            }
            _ => {}
        }
    }
    Ok(ApplyResult { moved, changed })
}

fn rule_row_by_id(db: &Connection, id: i64) -> Result<Option<MailRule>, String> {
    db.query_row(
        "SELECT id,name,enabled,priority,stop,conditions,actions,match_mode FROM mail_rules WHERE id=?1",
        [id],
        MailRule::from_row,
    )
    .optional()
    .map_err(err)
}

fn enabled_rules(db: &Connection) -> Result<Vec<MailRule>, String> {
    let mut stmt = db
        .prepare("SELECT id,name,enabled,priority,stop,conditions,actions,match_mode FROM mail_rules WHERE enabled=1 ORDER BY priority,id")
        .map_err(err)?;
    let rows = stmt.query_map([], MailRule::from_row).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn run_rule_on_mail(
    db: &mut Connection,
    rule: &MailRule,
    ctx: &MailCtx,
    respect_runs: bool,
) -> Result<Option<bool>, String> {
    let Some(rule_id) = rule.id else {
        return Ok(Some(false));
    };
    if respect_runs {
        let done: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM mail_rule_runs WHERE mail_id=?1 AND rule_id=?2)",
                params![ctx.id, rule_id],
                |r| r.get(0),
            )
            .map_err(err)?;
        if done {
            return Ok(Some(false));
        }
    }
    let Some(matched) = rule_matches(ctx, rule) else {
        return Ok(None);
    };
    if !matched {
        return Ok(Some(false));
    }
    apply_rule_actions(db, ctx, rule)?;
    db.execute(
        "INSERT OR IGNORE INTO mail_rule_runs(mail_id,rule_id) VALUES(?1,?2)",
        params![ctx.id, rule_id],
    )
    .map_err(err)?;
    Ok(Some(true))
}

#[derive(Serialize)]
pub(super) struct RulePreview {
    pub matches: Vec<Incoming>,
    pub total_matches: usize,
    pub pending_body: usize,
}

fn preview_rule_in_db(
    db: &Connection,
    rule: &MailRule,
    limit: Option<u32>,
) -> Result<RulePreview, String> {
    validate_rule(rule)?;
    let cap = limit.unwrap_or(50).clamp(1, 200) as usize;
    let ids: Vec<i64> = {
        let mut stmt = db
            .prepare("SELECT id FROM local_headers ORDER BY date_utc DESC,id DESC LIMIT 3000")
            .map_err(err)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    let mut matches = Vec::new();
    let mut total_matches = 0usize;
    let mut pending_body = 0usize;
    for id in ids {
        let Some(ctx) = mail_ctx(&db, id)? else {
            continue;
        };
        match rule_matches(&ctx, &rule) {
            Some(true) => {
                total_matches += 1;
                if matches.len() < cap {
                    let mut header = ctx.header;
                    header.account = ctx.account_key;
                    matches.push(header);
                }
            }
            None => pending_body += 1,
            Some(false) => {}
        }
    }
    Ok(RulePreview {
        matches,
        total_matches,
        pending_body,
    })
}

#[tauri::command(async)]
pub(super) fn preview_rule(
    rule: MailRule,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<RulePreview, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    preview_rule_in_db(&db, &rule, limit)
}

#[derive(Serialize)]
pub(super) struct RuleRunResult {
    pub changed: Vec<Incoming>,
    pub applied: usize,
    pub pending_body: usize,
}

fn mark_rule_stop_barrier(
    db: &mut Connection,
    mail_id: i64,
    remaining: &[MailRule],
) -> Result<(), String> {
    for rule in remaining {
        if let Some(rule_id) = rule.id {
            db.execute(
                "INSERT OR IGNORE INTO mail_rule_runs(mail_id,rule_id) VALUES(?1,?2)",
                params![mail_id, rule_id],
            )
            .map_err(err)?;
        }
    }
    Ok(())
}

fn apply_rules_in_db(
    db: &mut Connection,
    rules: &[MailRule],
    targets: Vec<i64>,
) -> Result<RuleRunResult, String> {
    for rule in rules {
        validate_rule(rule)?;
    }
    let mut applied = 0usize;
    let mut pending_body = 0usize;
    let mut changed_ids: Vec<i64> = Vec::new();
    for mail_id in targets {
        let Some(mut current_ctx) = mail_ctx(db, mail_id)? else {
            continue;
        };
        let mut any_changed = false;
        for (index, rule) in rules.iter().enumerate() {
            let outcome = run_rule_on_mail(db, rule, &current_ctx, true)?;
            match outcome {
                None => {
                    pending_body += 1;
                    break;
                }
                Some(true) => {
                    applied += 1;
                    any_changed = true;
                    if let Some(fresh) = mail_ctx(db, mail_id)? {
                        current_ctx = fresh;
                    }
                    if rule.stop {
                        mark_rule_stop_barrier(db, mail_id, &rules[index + 1..])?;
                        break;
                    }
                }
                Some(false) => {}
            }
        }
        if any_changed {
            changed_ids.push(mail_id);
        }
    }
    if changed_ids.is_empty() {
        return Ok(RuleRunResult {
            changed: Vec::new(),
            applied,
            pending_body,
        });
    }
    let json = serde_json::to_string(&changed_ids).map_err(err)?;
    let mut stmt = db
        .prepare("SELECT payload,account FROM local_headers WHERE id IN (SELECT value FROM json_each(?1))")
        .map_err(err)?;
    let rows = stmt
        .query_map([json], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(err)?;
    let mut changed = Vec::new();
    for row in rows {
        let (payload, account) = row.map_err(err)?;
        if let Ok(mut header) = serde_json::from_str::<Incoming>(&payload) {
            header.account = account;
            changed.push(header);
        }
    }
    Ok(RuleRunResult {
        changed,
        applied,
        pending_body,
    })
}

#[tauri::command(async)]
pub(super) fn apply_rules(
    rule_ids: Option<Vec<i64>>,
    mail_ids: Option<Vec<i64>>,
    app_handle: tauri::AppHandle,
) -> Result<RuleRunResult, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let rules = match rule_ids {
        Some(ids) if !ids.is_empty() => {
            let mut selected = Vec::new();
            for id in ids {
                if let Some(rule) = rule_row_by_id(&db, id)? {
                    if rule.enabled {
                        selected.push(rule);
                    }
                }
            }
            selected.sort_by_key(|r| (r.priority, r.id));
            selected
        }
        _ => enabled_rules(&db)?,
    };
    let targets: Vec<i64> = match mail_ids {
        Some(ids) => ids,
        None => {
            let mut stmt = db
                .prepare("SELECT id FROM local_headers ORDER BY date_utc DESC,id DESC LIMIT 500")
                .map_err(err)?;
            let rows = stmt.query_map([], |r| r.get(0)).map_err(err)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(err)?
        }
    };
    let result = apply_rules_in_db(&mut db, &rules, targets)?;
    if !result.changed.is_empty() {
        local::notify_move();
        for header in &result.changed {
            let _ = app_handle.emit("new-email", header);
        }
    }
    Ok(result)
}

/// Processes only messages that arrived after the first start with rules. Existing archive is never bulk-processed.
pub(super) async fn rules_worker(app: tauri::AppHandle) {
    let Ok(path) = cache_path(&app) else {
        return;
    };
    let mut first = true;
    loop {
        if first {
            first = false;
            let p = path.clone();
            let a = app.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(e) = process_new_rules(&p, &a) {
                    log::debug!("Rules worker: {}", e);
                }
            })
            .await;
        }
        tokio::time::sleep(Duration::from_secs(8)).await;
        let p = path.clone();
        let a = app.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(e) = process_new_rules(&p, &a) {
                log::debug!("Rules worker: {}", e);
            }
        })
        .await;
    }
}

fn process_new_rules(path: &std::path::Path, app: &tauri::AppHandle) -> Result<(), String> {
    let mut db = open_cache(path)?;
    process_new_rules_with_db(&mut db, Some(app))
}

fn process_new_rules_with_db(
    db: &mut Connection,
    app: Option<&tauri::AppHandle>,
) -> Result<(), String> {
    
    let baseline: Option<String> = db
        .query_row(
            "SELECT payload FROM settings WHERE key='stage3-rules-baseline'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    match baseline.and_then(|v| v.parse::<i64>().ok()) {
        None => {
            let max_id: i64 = db
                .query_row("SELECT coalesce(max(id),0) FROM local_mail", [], |r| r.get(0))
                .unwrap_or(0);
            db.execute(
                "INSERT OR REPLACE INTO settings(key,payload) VALUES('stage3-rules-baseline',?1)",
                [max_id.to_string()],
            )
            .map_err(err)?;
            return Ok(());
        }
        Some(old) => {
            db.execute(
                "INSERT OR IGNORE INTO mail_rule_pending(mail_id) SELECT id FROM local_mail WHERE id>?1",
                [old],
            )
            .map_err(err)?;
            let max_id: i64 = db
                .query_row("SELECT coalesce(max(id),?1) FROM local_mail", [old], |r| r.get(0))
                .unwrap_or(old);
            if max_id > old {
                db.execute(
                    "INSERT OR REPLACE INTO settings(key,payload) VALUES('stage3-rules-baseline',?1)",
                    [max_id.to_string()],
                )
                .map_err(err)?;
            }
        }
    }
    let rules = enabled_rules(db)?;
    if rules.is_empty() {
        return Ok(());
    }
    let pending: Vec<i64> = {
        let mut stmt = db
            .prepare("SELECT p.mail_id FROM mail_rule_pending p JOIN local_mail l ON l.id=p.mail_id ORDER BY p.mail_id LIMIT 60")
            .map_err(err)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    for mail_id in pending {
        let Some(initial) = mail_ctx(db, mail_id)? else {
            db.execute("DELETE FROM mail_rule_pending WHERE mail_id=?1", [mail_id])
                .map_err(err)?;
            continue;
        };
        let mut ctx = initial;
        let mut wait_body = false;
        let mut changed = false;
        let mut moved: Option<Incoming> = None;
        for (index, rule) in rules.iter().enumerate() {
            let Some(rule_id) = rule.id else {
                continue;
            };
            let done: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM mail_rule_runs WHERE mail_id=?1 AND rule_id=?2)",
                    params![mail_id, rule_id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if done {
                continue;
            }
            let Some(matched) = rule_matches(&ctx, rule) else {
                wait_body = true;
                break;
            };
            if !matched {
                continue;
            }
            let result = apply_rule_actions(db, &ctx, rule)?;
            db.execute(
                "INSERT OR IGNORE INTO mail_rule_runs(mail_id,rule_id) VALUES(?1,?2)",
                params![mail_id, rule_id],
            )
            .map_err(err)?;
            if result.changed {
                changed = true;
            }
            if result.moved.is_some() {
                moved = result.moved;
                changed = true;
            }
            if let Some(fresh) = mail_ctx(db, mail_id)? {
                ctx = fresh;
            }
            if rule.stop {
                mark_rule_stop_barrier(db, mail_id, &rules[index + 1..])?;
                break;
            }
        }
        if changed {
            if let Some(app) = app {
                let _ = app.emit("labels-changed", vec![mail_id]);
                if let Some(item) = moved {
                    let _ = app.emit("new-email", &item);
                } else if let Ok(Some(fresh)) = mail_ctx(db, mail_id) {
                    let _ = app.emit("new-email", &fresh.header);
                }
            }
        }
        if !wait_body {
            db.execute("DELETE FROM mail_rule_pending WHERE mail_id=?1", [mail_id])
                .map_err(err)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// IMAP folder management (create/rename/move only; DELETE is intentionally absent)
// ---------------------------------------------------------------------------
fn imap_utf7_encode(value: &str) -> String {
    let mut out = String::new();
    let mut pending: Vec<u16> = Vec::new();
    let flush = |pending: &mut Vec<u16>, out: &mut String| {
        if pending.is_empty() {
            return;
        }
        let mut bytes = Vec::with_capacity(pending.len() * 2);
        for unit in pending.iter() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
        out.push('&');
        let mut i = 0;
        while i < bytes.len() {
            let b0 = bytes[i] as u32;
            let b1 = if i + 1 < bytes.len() { bytes[i + 1] as u32 } else { 0 };
            let b2 = if i + 2 < bytes.len() { bytes[i + 2] as u32 } else { 0 };
            out.push(ALPHABET[((b0 >> 2) & 0x3f) as usize] as char);
            out.push(ALPHABET[(((b0 << 4) | (b1 >> 4)) & 0x3f) as usize] as char);
            if i + 1 < bytes.len() {
                out.push(ALPHABET[(((b1 << 2) | (b2 >> 6)) & 0x3f) as usize] as char);
            }
            if i + 2 < bytes.len() {
                out.push(ALPHABET[(b2 & 0x3f) as usize] as char);
            }
            i += 3;
        }
        out.push('-');
        pending.clear();
    };
    for ch in value.chars() {
        let code = ch as u32;
        if (0x20..=0x7e).contains(&code) {
            flush(&mut pending, &mut out);
            if ch == '&' {
                out.push_str("&-");
            } else {
                out.push(ch);
            }
        } else {
            let mut buf = [0u16; 2];
            for unit in ch.encode_utf16(&mut buf) {
                pending.push(*unit);
            }
        }
    }
    flush(&mut pending, &mut out);
    out
}

fn valid_folder_name(name: &str, delimiter: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= 120
        && !trimmed.contains(['\0', '\r', '\n'])
        && !trimmed.contains(delimiter)
        && trimmed != "." && trimmed != ".."
}

fn system_folder_attrs(db: &Connection, login: &str, folder: &str) -> Vec<String> {
    let raw: Option<String> = db
        .query_row(
            "SELECT payload FROM folder_cache WHERE account=?1",
            [login],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    raw.and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
        .and_then(|items| {
            items.into_iter().find_map(|item| {
                if item.get("name").and_then(|v| v.as_str()) == Some(folder) {
                    Some(
                        item.get("attributes")
                            .and_then(|v| v.as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str().map(|s| s.to_lowercase()))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    )
                } else {
                    None
                }
            })
        })
        .unwrap_or_default()
}

fn protected_system_folder(attrs: &[String], folder: &str) -> bool {
    if folder.eq_ignore_ascii_case("INBOX") {
        return true;
    }
    attrs.iter().any(|a| {
        let a = a.trim_start_matches('\\').to_lowercase();
        matches!(
            a.as_str(),
            "inbox" | "sent" | "drafts" | "trash" | "junk" | "archive" | "all" | "flagged"
        )
    })
}

async fn folder_session(
    host: &str,
    port: u16,
    login: &str,
    password: &str,
) -> Result<local::Session, String> {
    let _slot = mail_sync::permit(
        &serde_json::json!([host, port, login]).to_string(),
        mail_sync::Lane::Action,
    )
    .await?;
    let tcp = TcpStream::connect((host, port)).await.map_err(err)?;
    let tls = TlsConnector::new()
        .connect(host, tcp.compat())
        .await
        .map_err(err)?;
    Client::new(tls)
        .login(login, password)
        .await
        .map_err(|(e, _)| err(e))
}

fn rewrite_folder_references(
    db: &mut Connection,
    acct_key: &str,
    login: &str,
    old_name: &str,
    new_name: &str,
    delimiter: &str,
) -> Result<(), String> {
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let prefix = format!("{}{}", old_name, delimiter);
    let rewrite = |value: &str| -> Option<String> {
        if value == old_name {
            Some(new_name.to_string())
        } else if value.starts_with(&prefix) {
            Some(format!("{}{}", new_name, &value[old_name.len()..]))
        } else {
            None
        }
    };
    // Preserve local_mail ids (and therefore labels/documents) while following the renamed mailbox prefix.
    let local_folders: Vec<(i64, String)> = {
        let mut stmt = tx
            .prepare("SELECT id,local_folder FROM local_mail WHERE account=?1")
            .map_err(err)?;
        let rows = stmt
            .query_map([acct_key], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    for (id, folder) in local_folders {
        if let Some(next) = rewrite(&folder) {
            tx.execute(
                "UPDATE local_mail SET local_folder=?2,revision=revision+1 WHERE id=?1",
                params![id, next],
            )
            .map_err(err)?;
        }
    }
    let physical_folders: Vec<String> = {
        let mut stmt = tx
            .prepare("SELECT DISTINCT folder FROM local_mail WHERE account=?1")
            .map_err(err)?;
        let rows = stmt
            .query_map([acct_key], |r| r.get(0))
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    for folder in physical_folders {
        if let Some(next) = rewrite(&folder) {
            for sql in [
                "UPDATE local_mail SET folder=?2,revision=revision+1 WHERE account=?1 AND folder=?3",
                "UPDATE headers SET folder=?2,payload=json_set(payload,'$.folder',?2) WHERE account=?1 AND folder=?3",
                "UPDATE mail_locations SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE bodies SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE mail_body_segments SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE remote_message_structure SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE remote_mime_parts SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE mail_thread_keys SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE missing_mail_locations SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE mailbox_epochs SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE move_jobs SET target=CASE WHEN target=?3 THEN ?2 ELSE ?2 || substr(target,length(?3)+1) END WHERE (target=?3 OR (substr(target,1,length(?3))=?3 AND substr(target,length(?3)+1,1)=?4)) AND mail_id IN (SELECT id FROM local_mail WHERE account=?1)",
                "UPDATE pending_mail_moves SET target_folder=CASE WHEN target_folder=?3 THEN ?2 ELSE ?2 || substr(target_folder,length(?3)+1) END WHERE account=?1 AND (target_folder=?3 OR (substr(target_folder,1,length(?3))=?3 AND substr(target_folder,length(?3)+1,1)=?4))",
                "UPDATE pending_mail_moves SET source_folder=?2 WHERE account=?1 AND source_folder=?3",
                "UPDATE retired_locations SET folder=?2 WHERE account=?1 AND folder=?3",
                "UPDATE sent_links SET folder=?2 WHERE account=?1 AND folder=?3",
            ] {
                if sql.contains("move_jobs") || sql.contains("pending_mail_moves SET target_folder") {
                    tx.execute(sql, params![acct_key, next, folder, delimiter]).map_err(err)?;
                } else {
                    tx.execute(sql, params![acct_key, next, folder]).map_err(err)?;
                }
            }
        }
    }
    // Rewrite cached folder list so UI picks up the new names before the next network LIST.
    let cached: Option<String> = tx
        .query_row(
            "SELECT payload FROM folder_cache WHERE account=?1",
            [login],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    if let Some(raw) = cached {
        if let Ok(mut items) = serde_json::from_str::<Vec<serde_json::Value>>(&raw) {
            for item in &mut items {
                if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                    if let Some(next) = rewrite(name) {
                        item["name"] = serde_json::Value::String(next);
                    }
                }
            }
            tx.execute(
                "INSERT OR REPLACE INTO folder_cache VALUES(?1,?2)",
                params![login, serde_json::to_string(&items).map_err(err)?],
            )
            .map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}

#[tauri::command]
pub(super) async fn create_imap_folder(
    host: String,
    port: u16,
    login: String,
    password: String,
    parent: String,
    delimiter: String,
    name: String,
) -> Result<(), String> {
    let delimiter = if delimiter.is_empty() { "/".to_string() } else { delimiter };
    let name = name.trim();
    if !valid_folder_name(name, &delimiter) {
        return Err("Некорректное название папки".into());
    }
    if forbidden_rule_target(name) {
        return Err("Создание папок удаления и архива ограничено".into());
    }
    let full_utf8 = if parent.trim().is_empty() {
        name.to_string()
    } else {
        format!("{}{}{}", parent.trim_end_matches(&delimiter), delimiter, name)
    };
    if full_utf8
        .split(&delimiter)
        .any(|segment| forbidden_rule_target(segment))
    {
        return Err("Создание папок удаления и архива ограничено".into());
    }
    let full = imap_utf7_encode(&full_utf8);
    let mut session = folder_session(&host, port, &login, &password).await?;
    let result = session.create(&full).await.map_err(err);
    let _ = session.logout().await;
    result
}

#[tauri::command]
pub(super) async fn rename_imap_folder(
    host: String,
    port: u16,
    login: String,
    password: String,
    delimiter: String,
    old_name: String,
    new_name: String,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let delimiter = if delimiter.is_empty() { "/".to_string() } else { delimiter };
    if old_name.trim().is_empty() || new_name.trim().is_empty() || old_name == new_name {
        return Err("Некорректные имена папок".into());
    }
    if old_name.contains(['\0', '\r', '\n']) || new_name.contains(['\0', '\r', '\n']) {
        return Err("Некорректные имена папок".into());
    }
    if forbidden_rule_target(&old_name) {
        return Err("Системную папку нельзя переименовать или переместить".into());
    }
    let target_segments: Vec<&str> = new_name
        .split(|c| c == delimiter.chars().next().unwrap_or('/'))
        .collect();
    if target_segments.iter().any(|s| forbidden_rule_target(s)) {
        return Err("Перемещение в папки удаления и архива ограничено".into());
    }
    let path = cache_path(&app_handle)?;
    {
        let db = open_cache(&path)?;
        let attrs = system_folder_attrs(&db, &login, &old_name);
        if protected_system_folder(&attrs, &old_name) {
            return Err("Системную папку нельзя переименовать или переместить".into());
        }
        if attrs.iter().any(|a| a.contains("noselect")) {
            return Err("Служебную папку нельзя переименовать или переместить".into());
        }
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM json_each((SELECT payload FROM folder_cache WHERE account=?1)) WHERE json_extract(value,'$.name')=?2)",
                params![login, old_name],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if !exists {
            return Err("Папка не найдена в локальном кэше; обновите список папок".into());
        }
    }
    let mut session = folder_session(&host, port, &login, &password).await?;
    let result = session
        .rename(&imap_utf7_encode(&old_name), &imap_utf7_encode(&new_name))
        .await
        .map_err(err);
    let _ = session.logout().await;
    result?;
    let mut db = open_cache(&path)?;
    let acct_key = serde_json::json!([host, port, login]).to_string();
    rewrite_folder_references(&mut db, &acct_key, &login, &old_name, &new_name, &delimiter)?;
    let _ = app_handle.emit("folders-changed", &old_name);
    let _ = app_handle.emit("imap-cache-reset", serde_json::json!({"account": acct_key, "folder": new_name, "validity": 0}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf7_encodes_cyrillic_folders() {
        let encoded = imap_utf7_encode("Отчёты");
        assert!(encoded.starts_with('&') && encoded.ends_with('-'));
        assert!(encoded.is_ascii());
    }

    #[test]
    fn sanitizer_drops_scripts_and_handlers() {
        let dirty = r#"<p onclick="evil()">Hi<script>alert(1)</script><a href="javascript:alert(1)">x</a><img src="https://example.test/a.png"></p>"#;
        let clean = sanitize_html(dirty);
        assert!(!clean.to_lowercase().contains("<script"));
        assert!(!clean.to_lowercase().contains("onclick"));
        assert!(!clean.to_lowercase().contains("javascript:"));
        assert!(clean.contains("<p>Hi"));
        assert!(clean.contains("img"));
    }

    #[test]
    fn rule_rejects_delete_and_archive() {
        let rule = MailRule {
            id: None,
            name: "bad".into(),
            enabled: true,
            priority: 1,
            stop: false,
            match_mode: "all".into(),
            conditions: vec![RuleCondition {
                field: "subject".into(),
                operator: "contains".into(),
                value: "x".into(),
            }],
            actions: vec![RuleAction {
                kind: "move".into(),
                value: "Archive/Old".into(),
            }],
        };
        assert!(validate_rule(&rule).is_err());
        let mut good = rule;
        good.actions = vec![RuleAction {
            kind: "move".into(),
            value: "Orders".into(),
        }];
        assert!(validate_rule(&good).is_ok());
    }

    const ACCOUNT: &str = r#"["imap.example.test",993,"alex"]"#;
    const OTHER: &str = r#"["imap.example.test",993,"other"]"#;

    fn memory() -> Connection {
        open_cache(std::path::Path::new(":memory:")).unwrap()
    }

    fn seed(
        db: &Connection,
        account: &str,
        uid: u32,
        folder: &str,
        subject: &str,
        address: &str,
        extra: serde_json::Value,
    ) -> i64 {
        let mut obj = serde_json::Map::new();
        obj.insert("account".into(), serde_json::json!(account));
        obj.insert("folder".into(), serde_json::json!(folder));
        obj.insert("validity".into(), serde_json::json!(5));
        obj.insert("uid".into(), serde_json::json!(uid));
        obj.insert("key".into(), serde_json::json!(format!("5:{uid}")));
        obj.insert("sender".into(), serde_json::json!("Отправитель"));
        obj.insert("address".into(), serde_json::json!(address));
        obj.insert("subject".into(), serde_json::json!(subject));
        obj.insert("date".into(), serde_json::json!(""));
        obj.insert(
            "message_id".into(),
            serde_json::json!(format!("<{uid}@example.test>")),
        );
        obj.insert("unread".into(), serde_json::json!(true));
        obj.insert("starred".into(), serde_json::json!(false));
        if let serde_json::Value::Object(extra) = extra {
            for (k, v) in extra {
                obj.insert(k, v);
            }
        }
        let payload = serde_json::Value::Object(obj).to_string();
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,?2,5,?3,?4,100)",
            params![account, folder, uid, payload],
        )
        .unwrap();
        db.query_row(
            "SELECT id FROM local_mail WHERE account=?1 AND folder=?2 AND validity=5 AND uid=?3",
            params![account, folder, uid],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn add_body(db: &Connection, account: &str, folder: &str, uid: u32, text: &str) {
        let body = MailBody {
            text: text.to_string(),
            html: None,
        };
        db.execute(
            "INSERT OR REPLACE INTO bodies(account,folder,validity,uid,payload) VALUES(?1,?2,5,?3,?4)",
            params![
                account,
                folder,
                uid,
                serde_json::to_string(&body).unwrap()
            ],
        )
        .unwrap();
    }

    fn cond(field: &str, operator: &str, value: &str) -> RuleCondition {
        RuleCondition {
            field: field.into(),
            operator: operator.into(),
            value: value.into(),
        }
    }

    fn act(kind: &str, value: &str) -> RuleAction {
        RuleAction {
            kind: kind.into(),
            value: value.into(),
        }
    }

    fn rule(
        name: &str,
        priority: i64,
        mode: &str,
        stop: bool,
        conditions: Vec<RuleCondition>,
        actions: Vec<RuleAction>,
    ) -> MailRule {
        MailRule {
            id: None,
            name: name.into(),
            enabled: true,
            priority,
            stop,
            match_mode: mode.into(),
            conditions,
            actions,
        }
    }

    fn temp_path(prefix: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "barabachka-{prefix}-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn remove_db(path: &std::path::Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }

    #[test]
    fn sanitizer_checks_entities_styles_and_external_images() {
        let dirty = r#"<style>body{background:url(https://evil.test/x)}</style><script>alert(1)</script><iframe src="https://evil.test">x</iframe><svg><script>x</script></svg><p class="x" onmouseover="evil()" style="background:url(https://evil.test/a.png)">ok</p><a href="java&#x73;cript:alert(1)">x</a><a href="https://example.test/a?b=1&amp;c=2">ok</a><a href="mailto:a@example.test">mail</a><img src="https://example.test/a.png" alt="pic"><img src="data:image/png;base64,AAAA" alt="inline"><div style="background:url(data:image/png;base64,AAAA)">img</div><div style="background:url(data:image/png;base64,AAAA);background-image:url(http://evil.test/x)">mixed</div><table><tr><td colspan="2">cell</td></tr></table>"#;
        let clean = sanitize_html(dirty);
        let low = clean.to_lowercase();
        assert!(!low.contains("<script"));
        assert!(!low.contains("<style"));
        assert!(!low.contains("<iframe"));
        assert!(!low.contains("<svg"));
        assert!(!low.contains("onmouseover"));
        assert!(!low.contains("evil.test"));
        assert!(!low.contains("javascript:"));
        assert!(clean.contains("<p>ok</p>"));
        assert!(clean.contains("href=\"https://example.test/a?b=1&amp;c=2\""));
        assert!(clean.contains("href=\"mailto:a@example.test\""));
        assert!(clean.contains("src=\"data:image/png;base64,AAAA\""));
        assert!(clean.contains("<img alt=\"pic\">"));
        assert!(clean.contains("style=\"background:url(data:image/png;base64,AAAA)\""));
        assert!(clean.contains("<td colspan=\"2\">cell</td>"));
        assert_eq!(clean.matches("url(").count(), 1);
        // URLs without dangerous schemes are preserved verbatim.
        assert_eq!(
            sanitize_html("<a href=\"/local\">x</a>"),
            "<a href=\"/local\">x</a>"
        );
        assert_eq!(
            sanitize_html("<div style='color: red'>x</div>"),
            "<div style=\"color: red\">x</div>"
        );
    }

    #[test]
    fn migration_17_to_18_migrates_legacy_signature_once() {
        let path = temp_path("migration18");
        {
            let db = open_cache(&path).unwrap();
            db.execute(
                "INSERT INTO settings(key,payload) VALUES('smtp:[\"smtp.example.test\",465,\"alex\"]',?1)",
                [serde_json::json!({"login":"alex","signature":"Best,\n<Alex> & Co"}).to_string()],
            )
            .unwrap();
            db.execute_batch("DROP TABLE IF EXISTS quick_replies; DROP TABLE IF EXISTS signatures; DROP TABLE IF EXISTS templates; DROP TABLE IF EXISTS mail_rule_pending; DROP TABLE IF EXISTS mail_rule_runs; DROP TABLE IF EXISTS mail_rules; DROP TABLE IF EXISTS mail_labels; DROP TABLE IF EXISTS labels; DELETE FROM storage_migrations WHERE version=18; PRAGMA user_version=17;")
                .unwrap();
        }
        {
            let db = open_cache(&path).unwrap();
            assert_eq!(
                db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                crate::commercial_memory::SCHEMA_VERSION
            );
            let account = r#"smtp:["smtp.example.test",465,"alex"]"#;
            let rows = list_signatures_in_db(&db, Some(account.into())).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, format!("legacy:{account}"));
            assert_eq!(rows[0].body_text, "Best,\n<Alex> & Co");
            assert!(rows[0].body_html.contains("&lt;Alex&gt; &amp; Co"));
            assert!(rows[0].body_html.contains("<br>"));
            assert!(rows[0].is_default_new && rows[0].is_default_reply && rows[0].is_default_forward);
            assert_eq!(
                db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        let db = open_cache(&path).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM signatures", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        drop(db);
        remove_db(&path);
    }

    #[test]
    fn labels_crud_assign_remove_and_fk_cascade() {
        let mut db = memory();
        let label = save_label_in_db(&db, None, "  Клиенты  ", "#12abEF").unwrap();
        assert_eq!(label.name, "Клиенты");
        assert!(save_label_in_db(&db, None, "клиенты", "").is_err());
        assert!(save_label_in_db(&db, None, "Клиенты", "#000000").is_err());
        assert!(save_label_in_db(&db, None, "", "#000000").is_err());
        assert!(save_label_in_db(&db, None, "Bad", "red").is_err());
        let vip = save_label_in_db(&db, None, "VIP", "").unwrap();
        assert!(save_label_in_db(&db, None, "vip", "#ffffff").is_err());
        let updated = save_label_in_db(&db, Some(vip.id), "Vip", "#000000").unwrap();
        assert_eq!(updated.name, "Vip");
        assert!(save_label_in_db(&db, Some(99999), "X", "#000000").is_err());

        // Unicode sorting must fold Cyrillic case.
        save_label_in_db(&db, None, "Яблоко", "#000000").unwrap();
        save_label_in_db(&db, None, "арбуз", "#000000").unwrap();
        let names: Vec<String> = list_labels_in_db(&db)
            .unwrap()
            .into_iter()
            .map(|l| l.name)
            .collect();
        assert_eq!(names, vec!["Vip", "арбуз", "Клиенты", "Яблоко"]);

        let mail = seed(&db, ACCOUNT, 1, "INBOX", "Label test", "a@example.test", serde_json::json!({}));
        let other = seed(&db, ACCOUNT, 2, "INBOX", "Other", "b@example.test", serde_json::json!({}));
        set_mail_labels_in_db(&mut db, &[mail, other], &[label.id, updated.id], &[]).unwrap();
        set_mail_labels_in_db(&mut db, &[other], &[], &[updated.id]).unwrap();
        // Unknown ids and missing mail ids do not create rows.
        set_mail_labels_in_db(&mut db, &[mail, 99999], &[88888], &[]).unwrap();
        let groups = labels_for_mails_in_db(&db, vec![mail, other]).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].mail_id, mail);
        assert_eq!(
            groups[0].labels.iter().map(|l| l.id).collect::<Vec<_>>(),
            vec![updated.id, label.id]
        );
        assert_eq!(
            groups[1].labels.iter().map(|l| l.id).collect::<Vec<_>>(),
            vec![label.id]
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        db.execute("DELETE FROM labels WHERE id=?1", [updated.id]).unwrap();
        let groups = labels_for_mails_in_db(&db, vec![mail]).unwrap();
        assert_eq!(
            groups[0].labels.iter().map(|l| l.id).collect::<Vec<_>>(),
            vec![label.id]
        );
        db.execute("DELETE FROM local_mail WHERE id=?1", [mail]).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_labels WHERE mail_id=?1",
                [mail],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }

    #[test]
    fn urgent_system_label_is_stable_and_ordinary_label_deletion_keeps_mail() {
        let mut db = memory();
        let urgent = ensure_urgent_label_in_db(&db).unwrap();
        assert_eq!(urgent.name, URGENT_LABEL_NAME);
        assert_eq!(urgent.color, URGENT_LABEL_COLOR);
        let again = ensure_urgent_label_in_db(&db).unwrap();
        assert_eq!(again.id, urgent.id);
        assert_eq!(
            db.query_row("SELECT count(*) FROM labels WHERE barabachka_lower(name)='срочно'", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert!(save_label_in_db(&db, Some(urgent.id), "Другое", "#000000").is_err());
        assert!(delete_label_in_db(&db, urgent.id).is_err());

        let normal = save_label_in_db(&db, None, "Клиенты", "#123456").unwrap();
        let other = save_label_in_db(&db, None, "VIP", "#654321").unwrap();
        let mail = seed(&db, ACCOUNT, 1, "INBOX", "Urgent test", "a@example.test", serde_json::json!({}));
        set_mail_labels_in_db(&mut db, &[mail], &[urgent.id, normal.id, other.id], &[]).unwrap();
        let counts = label_mail_counts_in_db(&db).unwrap();
        assert_eq!(counts.iter().find(|c| c.label_id == urgent.id).unwrap().count, 1);
        let removed = delete_label_in_db(&db, normal.id).unwrap();
        assert_eq!(removed, vec![mail]);
        let remaining: Vec<i64> = labels_for_mails_in_db(&db, vec![mail])
            .unwrap()
            .into_iter()
            .flat_map(|g| g.labels)
            .map(|l| l.id)
            .collect();
        assert!(remaining.contains(&urgent.id));
        assert!(remaining.contains(&other.id));
        assert!(!remaining.contains(&normal.id));
        assert!(db
            .query_row("SELECT count(*) FROM local_mail WHERE id=?1", [mail], |r| r.get::<_, i64>(0))
            .unwrap()
            == 1);
    }

    #[test]
    fn templates_and_signatures_crud_is_sanitized_and_sorted() {
        let mut db = memory();
        assert!(save_template_in_db(
            &db,
            MailTemplate {
                id: String::new(),
                name: "   ".into(),
                subject: String::new(),
                body_text: String::new(),
                body_html: String::new(),
                category: String::new(),
                favorite: false,
            }
        )
        .is_err());
        let t1 = save_template_in_db(
            &db,
            MailTemplate {
                id: String::new(),
                name: "Яблоко".into(),
                subject: "S".into(),
                body_text: "Текст".into(),
                body_html: "<p>Hi</p><script>bad()</script>".into(),
                category: "Общие".into(),
                favorite: false,
            },
        )
        .unwrap();
        assert!(!t1.id.is_empty());
        assert_eq!(t1.body_html, "<p>Hi</p>");
        let t2 = save_template_in_db(
            &db,
            MailTemplate {
                id: String::new(),
                name: "арбуз".into(),
                subject: String::new(),
                body_text: String::new(),
                body_html: String::new(),
                category: "Общие".into(),
                favorite: false,
            },
        )
        .unwrap();
        let t3 = save_template_in_db(
            &db,
            MailTemplate {
                id: String::new(),
                name: "Быстрый ответ".into(),
                subject: String::new(),
                body_text: "Принято".into(),
                body_html: "<b>Принято</b>".into(),
                category: "Быстрый ответ".into(),
                favorite: true,
            },
        )
        .unwrap();
        assert_eq!(
            list_templates_in_db(&db)
                .unwrap()
                .into_iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            vec![t3.id.clone(), t2.id.clone(), t1.id.clone()]
        );
        let updated = save_template_in_db(
            &db,
            MailTemplate {
                id: t1.id.clone(),
                name: "Яблоко 2".into(),
                subject: "S2".into(),
                body_text: "Текст 2".into(),
                body_html: "<p>Hi2</p>".into(),
                category: "Общие".into(),
                favorite: true,
            },
        )
        .unwrap();
        assert_eq!(updated.name, "Яблоко 2");
        let list = list_templates_in_db(&db).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(
            list.into_iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![t3.id.clone(), t1.id.clone(), t2.id.clone()]
        );

        let sig1 = save_signature_in_db(
            &mut db,
            Signature {
                id: String::new(),
                account: "smtp:a".into(),
                name: "Основная".into(),
                body_html: "<b>Alex</b><script>x</script>".into(),
                body_text: "Alex".into(),
                is_default_new: true,
                is_default_reply: true,
                is_default_forward: true,
            },
        )
        .unwrap();
        assert_eq!(sig1.body_html, "<b>Alex</b>");
        assert!(save_signature_in_db(
            &mut db,
            Signature {
                id: String::new(),
                account: String::new(),
                name: "X".into(),
                body_html: String::new(),
                body_text: String::new(),
                is_default_new: false,
                is_default_reply: false,
                is_default_forward: false,
            }
        )
        .is_err());
        assert!(save_signature_in_db(
            &mut db,
            Signature {
                id: String::new(),
                account: "smtp:a".into(),
                name: " ".into(),
                body_html: String::new(),
                body_text: String::new(),
                is_default_new: false,
                is_default_reply: false,
                is_default_forward: false,
            }
        )
        .is_err());
        let sig2 = save_signature_in_db(
            &mut db,
            Signature {
                id: String::new(),
                account: "smtp:a".into(),
                name: "Краткая".into(),
                body_html: "<i>A</i>".into(),
                body_text: "A".into(),
                is_default_new: true,
                is_default_reply: false,
                is_default_forward: false,
            },
        )
        .unwrap();
        save_signature_in_db(
            &mut db,
            Signature {
                id: String::new(),
                account: "smtp:b".into(),
                name: "Другая".into(),
                body_html: "<p>B</p>".into(),
                body_text: "B".into(),
                is_default_new: true,
                is_default_reply: true,
                is_default_forward: true,
            },
        )
        .unwrap();
        let a = list_signatures_in_db(&db, Some("smtp:a".into())).unwrap();
        assert_eq!(a.len(), 2);
        let old = a.iter().find(|s| s.id == sig1.id).unwrap();
        assert!(!old.is_default_new);
        assert!(old.is_default_reply && old.is_default_forward);
        let new = a.iter().find(|s| s.id == sig2.id).unwrap();
        assert!(new.is_default_new);
        let all = list_signatures_in_db(&db, None).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn rule_validation_covers_fields_operators_and_forbidden_targets() {
        let base = rule(
            "r",
            1,
            "all",
            false,
            vec![cond("subject", "contains", "x")],
            vec![act("move", "Orders")],
        );
        assert!(validate_rule(&base).is_ok());
        let mut bad = base.clone();
        bad.conditions = vec![];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.conditions = vec![cond("unknown", "contains", "x")];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.conditions = vec![cond("subject", "regex", "x")];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.actions = vec![act("delete", "")];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.actions = vec![act("trash", "")];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.actions = vec![act("archive", "")];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.actions = vec![act("move", "Корзина/2025")];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.actions = vec![act("label", "  ")];
        assert!(validate_rule(&bad).is_err());
        let mut bad = base.clone();
        bad.match_mode = "xor".into();
        assert!(validate_rule(&bad).is_err());
        for op in ["contains", "not_contains", "equals", "not_equals", "starts_with", "ends_with"] {
            let mut ok = base.clone();
            ok.conditions = vec![cond("subject", op, "x")];
            assert!(validate_rule(&ok).is_ok());
        }
    }

    #[test]
    fn rules_preview_apply_stop_and_idempotency() {
        let mut db = memory();
        let m1 = seed(
            &db,
            ACCOUNT,
            1,
            "INBOX",
            "Счёт на оплату",
            "billing@example.test",
            serde_json::json!({"to": ["alex@example.test"]}),
        );
        add_body(&db, ACCOUNT, "INBOX", 1, "Прошу оплатить счёт");
        let m2 = seed(&db, ACCOUNT, 2, "INBOX", "Привет", "friend@example.test", serde_json::json!({}));
        add_body(&db, ACCOUNT, "INBOX", 2, "Просто текст");

        let r1 = save_rule_in_db(
            &db,
            &rule(
                "Счета",
                1,
                "all",
                true,
                vec![cond("subject", "contains", "счёт")],
                vec![
                    act("label", "Важное"),
                    act("read", ""),
                    act("star", ""),
                ],
            ),
        )
        .unwrap();
        let r2 = save_rule_in_db(
            &db,
            &rule(
                "Второе",
                2,
                "all",
                false,
                vec![cond("subject", "equals", "Счёт на оплату")],
                vec![act("label", "Второе")],
            ),
        )
        .unwrap();
        assert_eq!(list_rules_in_db(&db).unwrap().len(), 2);

        let preview = preview_rule_in_db(&db, &r1, None).unwrap();
        assert_eq!(preview.total_matches, 1);
        assert_eq!(preview.matches[0].local_id, m1);
        assert_eq!(preview.pending_body, 0);
        assert_eq!(preview_rule_in_db(&db, &r2, None).unwrap().total_matches, 1);

        let result = apply_rules_in_db(&mut db, &[r1.clone(), r2.clone()], vec![m1, m2]).unwrap();
        assert_eq!(result.applied, 1);
        assert_eq!(result.changed.len(), 1);
        assert_eq!(result.pending_body, 0);
        let labels = labels_for_mails_in_db(&db, vec![m1]).unwrap();
        assert_eq!(
            labels[0].labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            vec!["Важное"]
        );
        assert_eq!(
            db.query_row("SELECT unread FROM local_mail WHERE id=?1", [m1], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        let starred: bool = db
            .query_row(
                "SELECT json_extract(local_headers.payload,'$.starred') FROM local_headers WHERE id=?1",
                [m1],
                |r| r.get(0),
            )
            .unwrap();
        assert!(starred);

        let again = apply_rules_in_db(&mut db, &[r1.clone(), r2.clone()], vec![m1, m2]).unwrap();
        assert_eq!(again.applied, 0);
        assert!(again.changed.is_empty());

        // Editing a rule clears its run history and makes it applicable again.
        let mut edited = r1.clone();
        edited.name = "Счета v2".into();
        save_rule_in_db(&db, &edited).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_rule_runs WHERE rule_id=?1",
                [r1.id.unwrap()],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        let third = apply_rules_in_db(&mut db, &[edited], vec![m1]).unwrap();
        assert_eq!(third.applied, 1);
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_rule_runs WHERE rule_id=?1",
                [r1.id.unwrap()],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn rules_support_any_mode_attachments_and_forbidden_runtime_targets() {
        let mut db = memory();
        let m1 = seed(
            &db,
            ACCOUNT,
            1,
            "INBOX",
            "Договор",
            "client@example.test",
            serde_json::json!({"to": ["alex@example.test"], "cc": ["boss@example.test"]}),
        );
        add_body(&db, ACCOUNT, "INBOX", 1, "Во вложении договор");
        db.execute(
            "INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,disposition,encoded_size,is_attachment) VALUES(?1,'INBOX',5,1,'2','application/pdf','Счёт.pdf','attachment',10,1)",
            [ACCOUNT],
        )
        .unwrap();
        let any = rule(
            "any",
            1,
            "any",
            false,
            vec![
                cond("subject", "contains", "нет такого"),
                cond("body", "contains", "договор"),
            ],
            vec![act("label", "Поиск")],
        );
        let preview = preview_rule_in_db(&db, &any, None).unwrap();
        assert_eq!(preview.total_matches, 1);
        let attachment = rule(
            "attach",
            2,
            "all",
            false,
            vec![
                cond("has_attachment", "equals", "true"),
                cond("attachment_name", "contains", "счёт"),
                cond("attachment_ext", "equals", "pdf"),
                cond("recipient", "contains", "boss@example.test"),
                cond("account", "equals", "alex"),
                cond("folder", "equals", "INBOX"),
            ],
            vec![act("unread", "")],
        );
        assert_eq!(preview_rule_in_db(&db, &attachment, None).unwrap().total_matches, 1);
        let forbidden = rule(
            "bad",
            1,
            "all",
            false,
            vec![cond("subject", "contains", "Договор")],
            vec![act("move", "Archive")],
        );
        assert!(apply_rules_in_db(&mut db, &[forbidden], vec![m1]).is_err());
    }

    #[test]
    fn rules_move_uses_existing_queue_and_keeps_identity_and_labels() {
        let mut db = memory();
        let mail = seed(&db, ACCOUNT, 7, "INBOX", "Заказ", "shop@example.test", serde_json::json!({}));
        let label = save_label_in_db(&db, None, "Заказы", "#00aa00").unwrap();
        set_mail_labels_in_db(&mut db, &[mail], &[label.id], &[]).unwrap();
        let move_rule = save_rule_in_db(
            &db,
            &rule(
                "Move orders",
                1,
                "all",
                false,
                vec![cond("subject", "equals", "Заказ")],
                vec![act("move", "Orders"), act("label", "Заказы")],
            ),
        )
        .unwrap();
        let result = apply_rules_in_db(&mut db, &[move_rule], vec![mail]).unwrap();
        assert_eq!(result.applied, 1);
        let (target, phase): (String, String) = db
            .query_row(
                "SELECT target,phase FROM move_jobs WHERE mail_id=?1",
                [mail],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(target, "Orders");
        assert_eq!(phase, "queued");
        assert_eq!(
            db.query_row("SELECT local_folder FROM local_mail WHERE id=?1", [mail], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Orders"
        );
        assert_eq!(
            db.query_row("SELECT folder FROM local_mail WHERE id=?1", [mail], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "INBOX"
        );
        let groups = labels_for_mails_in_db(&db, vec![mail]).unwrap();
        assert_eq!(groups[0].labels.len(), 1);
        assert_eq!(groups[0].labels[0].id, label.id);
    }

    #[test]
    fn new_mail_rules_baseline_waits_for_body_and_stays_idempotent() {
        let mut db = memory();
        let old = seed(&db, ACCOUNT, 1, "INBOX", "Старое", "old@example.test", serde_json::json!({}));
        add_body(&db, ACCOUNT, "INBOX", 1, "оплатить старое");
        save_rule_in_db(
            &db,
            &rule(
                "Оплата",
                1,
                "all",
                false,
                vec![cond("body", "contains", "оплатить")],
                vec![act("label", "Оплата")],
            ),
        )
        .unwrap();
        // First run records the baseline and never processes the existing archive.
        process_new_rules_with_db(&mut db, None).unwrap();
        let baseline: String = db
            .query_row(
                "SELECT payload FROM settings WHERE key='stage3-rules-baseline'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(baseline, old.to_string());
        assert_eq!(labels_for_mails_in_db(&db, vec![old]).unwrap().len(), 0);
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_rule_pending", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );

        let fresh = seed(&db, ACCOUNT, 2, "INBOX", "Новое", "new@example.test", serde_json::json!({}));
        process_new_rules_with_db(&mut db, None).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_rule_pending WHERE mail_id=?1", [fresh], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(labels_for_mails_in_db(&db, vec![fresh]).unwrap().len(), 0);
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_rule_runs WHERE mail_id=?1",
                [fresh],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );

        add_body(&db, ACCOUNT, "INBOX", 2, "Нужно срочно оплатить");
        process_new_rules_with_db(&mut db, None).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM mail_rule_pending", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        let labels = labels_for_mails_in_db(&db, vec![fresh]).unwrap();
        assert_eq!(labels[0].labels.len(), 1);
        assert_eq!(labels[0].labels[0].name, "Оплата");
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_rule_runs WHERE mail_id=?1",
                [fresh],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(labels_for_mails_in_db(&db, vec![old]).unwrap().len(), 0);

        process_new_rules_with_db(&mut db, None).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_rule_runs WHERE mail_id=?1",
                [fresh],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM mail_labels WHERE mail_id=?1",
                [fresh],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn folder_helpers_encode_utf7_and_protect_system_folders() {
        assert_eq!(imap_utf7_encode("Orders"), "Orders");
        assert_eq!(imap_utf7_encode("A&B"), "A&-B");
        let encoded = imap_utf7_encode("Отчёты/2025");
        assert!(encoded.contains('&'));
        assert!(encoded.is_ascii());
        assert!(valid_folder_name("Orders", "/"));
        assert!(!valid_folder_name("A/B", "/"));
        assert!(!valid_folder_name("", "/"));
        assert!(!valid_folder_name("..", "/"));
        assert!(!valid_folder_name(&"x".repeat(121), "/"));
        assert!(forbidden_rule_target("Archive"));
        assert!(forbidden_rule_target("Trash/2025"));
        assert!(forbidden_rule_target("Корзина"));
        assert!(forbidden_rule_target("Архив"));
        assert!(!forbidden_rule_target("Orders"));
        assert!(protected_system_folder(&[], "INBOX"));
        assert!(protected_system_folder(&["\\Sent".into()], "Отправленные"));
        assert!(protected_system_folder(&["\\Trash".into()], "Trash"));
        assert!(!protected_system_folder(&[], "Orders"));
        let db = memory();
        db.execute(
            "INSERT INTO folder_cache VALUES('alex',?1)",
            [serde_json::json!([{"name":"Отправленные","attributes":["\\Sent"]},{"name":"Orders","attributes":[]}]).to_string()],
        )
        .unwrap();
        assert!(protected_system_folder(
            &system_folder_attrs(&db, "alex", "Отправленные"),
            "Отправленные"
        ));
        assert!(!protected_system_folder(
            &system_folder_attrs(&db, "alex", "Orders"),
            "Orders"
        ));
    }

    #[test]
    fn folder_rename_rewrites_local_references_and_preserves_labels() {
        let mut db = memory();
        let mail = seed(&db, ACCOUNT, 10, "Старые", "Письмо", "a@example.test", serde_json::json!({}));
        add_body(&db, ACCOUNT, "Старые", 10, "Секретный текст письма");
        let sub = seed(&db, ACCOUNT, 12, "Старые/2025", "Подпапка", "b@example.test", serde_json::json!({}));
        add_body(&db, ACCOUNT, "Старые/2025", 12, "Текст подпапки");
        let other = seed(&db, OTHER, 11, "Старые", "Чужое", "c@example.test", serde_json::json!({}));
        add_body(&db, OTHER, "Старые", 11, "Другой аккаунт");
        let label = save_label_in_db(&db, None, "Метка", "#112233").unwrap();
        set_mail_labels_in_db(&mut db, &[mail, sub], &[label.id], &[]).unwrap();
        db.execute(
            "INSERT INTO mail_messages(id,account,raw) VALUES('m1',?1,x'00')",
            [ACCOUNT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'Старые',5,10,'m1')",
            [ACCOUNT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mailbox_epochs(account,folder,validity) VALUES(?1,'Старые',5)",
            [ACCOUNT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO retired_locations(account,folder,validity,uid) VALUES(?1,'Старые',5,99)",
            [ACCOUNT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO move_jobs(mail_id,target,phase) VALUES(?1,'Старые/Вложенная','queued')",
            [mail],
        )
        .unwrap();
        db.execute(
            "INSERT INTO move_jobs(mail_id,target,phase) VALUES(?1,'Старые/Other','queued')",
            [other],
        )
        .unwrap();
        db.execute(
            "INSERT INTO pending_mail_moves(account,source_folder,source_validity,source_uid,target_folder,message_id) VALUES(?1,'Старые',5,10,'Старые/Target','m1')",
            [ACCOUNT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO folder_cache VALUES('alex',?1)",
            [serde_json::json!([
                {"name":"INBOX","attributes":["\\Inbox"]},
                {"name":"Старые","attributes":[]},
                {"name":"Старые/2025","attributes":[]}
            ])
            .to_string()],
        )
        .unwrap();

        rewrite_folder_references(&mut db, ACCOUNT, "alex", "Старые", "Новые", "/").unwrap();

        assert_eq!(
            db.query_row("SELECT folder,local_folder FROM local_mail WHERE id=?1", [mail], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .unwrap(),
            ("Новые".to_string(), "Новые".to_string())
        );
        assert_eq!(
            db.query_row("SELECT local_folder FROM local_mail WHERE id=?1", [sub], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Новые/2025"
        );
        assert_eq!(
            db.query_row("SELECT folder FROM local_mail WHERE id=?1", [other], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Старые"
        );
        assert_eq!(
            db.query_row(
                "SELECT folder,json_extract(payload,'$.folder') FROM headers WHERE account=?1 AND uid=10",
                [ACCOUNT],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            )
            .unwrap(),
            ("Новые".to_string(), "Новые".to_string())
        );
        assert_eq!(
            db.query_row("SELECT folder FROM bodies WHERE account=?1 AND uid=10", [ACCOUNT], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Новые"
        );
        assert_eq!(
            db.query_row("SELECT folder FROM mail_locations WHERE message_id='m1'", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Новые"
        );
        assert_eq!(
            db.query_row("SELECT folder FROM mailbox_epochs WHERE account=?1", [ACCOUNT], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Новые"
        );
        assert_eq!(
            db.query_row("SELECT folder FROM retired_locations WHERE account=?1", [ACCOUNT], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "Новые"
        );
        for (id, target) in [(mail, "Новые/Вложенная"), (other, "Старые/Other")] {
            assert_eq!(
                db.query_row("SELECT target FROM move_jobs WHERE mail_id=?1", [id], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                target
            );
        }
        assert_eq!(
            db.query_row(
                "SELECT source_folder,target_folder FROM pending_mail_moves WHERE source_uid=10",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            )
            .unwrap(),
            ("Новые".to_string(), "Новые/Target".to_string())
        );
        let groups = labels_for_mails_in_db(&db, vec![mail, sub]).unwrap();
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|g| g.labels.len() == 1 && g.labels[0].id == label.id));
        let cache: String = db
            .query_row(
                "SELECT payload FROM folder_cache WHERE account='alex'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let names: Vec<String> = serde_json::from_str::<Vec<serde_json::Value>>(&cache)
            .unwrap()
            .into_iter()
            .map(|v| v["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(names, vec!["INBOX", "Новые", "Новые/2025"]);
        let fts_hits: i64 = db
            .query_row(
                "SELECT count(*) FROM mail_search WHERE mail_search MATCH '\"секретный\"' AND account=?1 AND folder='Новые'",
                [ACCOUNT],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fts_hits, 1);
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn stage3_never_exposes_destructive_folder_or_mail_commands() {
        let stage3_source = include_str!("stage3.rs");
        let local_source = include_str!("local.rs");
        let lib_source = include_str!("lib.rs");
        let patterns = [
            concat!("uid_", "expunge"),
            concat!(".expunge", "("),
            concat!("session.delete", "("),
            concat!("store(.*\\\\", "Deleted"),
        ];
        for source in [stage3_source, local_source] {
            for pattern in patterns {
                assert!(!source.contains(pattern), "unexpected IMAP command {pattern}");
            }
        }
        let forbidden = [
            concat!("delete_", "imap_folder"),
            concat!("delete_", "folder"),
            concat!("delete_", "mail"),
            concat!("archive_", "mail"),
            concat!("move_to_", "trash"),
        ];
        for name in forbidden {
            assert!(!lib_source.contains(name), "unexpected command {name}");
            assert!(!stage3_source.contains(name), "unexpected command {name}");
        }
    }
}
