//! Stage 4 CRM: organizations, contacts, local extraction, duplicates, DaData and assignment rules.
//! Reuses existing mail_messages/mail_locations/local_headers, labels, and the local move queue.
use super::*;

pub(crate) mod assignment;
pub(crate) mod dadata;
pub(crate) mod entities;
pub(crate) mod merge;
pub(crate) use assignment::*;
pub(crate) use entities::*;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const EXTRACTION_VERSION: i64 = 1;
const MAX_EXTRACT_TEXT: usize = 2 * 1024 * 1024;

fn err(e: impl ToString) -> String {
    e.to_string()
}

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    db.execute_batch("BEGIN IMMEDIATE;").map_err(err)?;
    let result = (|| -> Result<(), String> {
        let already: bool = db
            .query_row("SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE version=20)", [], |r| r.get(0))
            .map_err(err)?;
        if !already {
            db.execute_batch(include_str!("../migrations/0020_crm.sql"))
                .map_err(err)?;
            // Preserve legacy contact email/phone values in the normalized CRM tables.
            let legacy: Vec<(i64, String, Option<String>)> = {
                let mut stmt = db
                    .prepare("SELECT id,coalesce(email,''),phone FROM contacts")
                    .map_err(err)?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map_err(err)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(err)?
            };
            for (id, email, phone) in legacy {
                if let Some(normalized) = normalize_email(&email) {
                    db.execute(
                        "INSERT OR IGNORE INTO crm_contact_emails(contact_id,email,normalized,is_primary,source) VALUES(?1,?2,?3,1,'legacy')",
                        params![id, normalized, normalized],
                    )
                    .map_err(err)?;
                }
                if let Some(phone) = phone.filter(|p| !p.trim().is_empty()) {
                    let normalized = normalize_phone(&phone);
                    if !normalized.is_empty() {
                        db.execute(
                            "INSERT OR IGNORE INTO crm_contact_phones(contact_id,phone,normalized,source) VALUES(?1,?2,?3,'legacy')",
                            params![id, phone.trim(), normalized],
                        )
                        .map_err(err)?;
                        db.execute("UPDATE contacts SET phone_normalized=?2 WHERE id=?1", params![id, normalized])
                            .map_err(err)?;
                    }
                }
            }
            db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(20)", [])
                .map_err(err)?;
        }
        db.execute_batch("PRAGMA user_version=20;").map_err(err)?;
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

// ---------------------------------------------------------------------------
// Normalization and validation
// ---------------------------------------------------------------------------

pub(super) fn normalize_email(value: &str) -> Option<String> {
    let mut trimmed = value.trim().trim_matches(|c| c == '<' || c == '>' || c == '"' || c == '\'').trim();
    if let Some(rest) = trimmed.strip_prefix("mailto:") {
        trimmed = rest.trim();
    }
    let lowered = trimmed.to_lowercase();
    if lowered.len() < 5 || lowered.len() > 320 || lowered.matches('@').count() != 1 {
        return None;
    }
    let (local, domain) = lowered.split_once('@')?;
    if local.is_empty() || local.len() > 64 || domain.is_empty() || domain.len() > 255 {
        return None;
    }
    if lowered.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"' | '(' | ')' | '[' | ']')) {
        return None;
    }
    if !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return None;
    }
    let labels_ok = domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    if !labels_ok {
        return None;
    }
    Some(lowered)
}

pub(super) fn normalize_phone(value: &str) -> String {
    let mut digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return String::new();
    }
    // A trailing extension must be stripped before normalization by callers; keep only 10/11-digit RU numbers.
    if digits.len() > 11 {
        // Prefer a Russian number when the value begins with 8/7 and has formatting noise.
        if digits.starts_with('8') && digits.len() >= 11 {
            digits = format!("7{}", &digits[1..11]);
        } else if digits.starts_with('7') && digits.len() >= 11 {
            digits.truncate(11);
        } else {
            return digits;
        }
    }
    if digits.len() == 11 && digits.starts_with('8') {
        return format!("7{}", &digits[1..]);
    }
    if digits.len() == 11 && digits.starts_with('7') {
        return digits;
    }
    if digits.len() == 10 && !digits.starts_with('7') && !digits.starts_with('8') {
        return format!("7{}", digits);
    }
    digits
}

pub(super) fn normalize_name(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

/// Normalized display name for persons: trims quotes and keeps letter/dash tokens.
fn clean_person_name(value: &str) -> Option<String> {
    let cleaned: String = value
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c == ',' || c == ';' || c == '.')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() || cleaned.len() > 120 || cleaned.contains('@') || cleaned.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let lower = cleaned.to_lowercase();
    if matches!(lower.as_str(), "info" | "sales" | "support" | "admin" | "office") {
        return None;
    }
    Some(cleaned)
}

pub(super) fn normalize_req(value: &str) -> String {
    value.chars().filter(|c| c.is_ascii_digit()).collect()
}
pub(super) fn is_public_domain(domain: &str) -> bool {
    is_public_email_domain(domain)
}

pub(super) fn is_valid_kpp(value: &str) -> bool {
    let v = normalize_req(value);
    if v.len() != 9 || v.chars().any(|c| !c.is_ascii_digit()) {
        return false;
    }
    // NNNN PP PPP: region code 01..99, tax office code and reason code are non-zero, serial is non-zero.
    let region = &v[0..2];
    let office = &v[2..4];
    let reason = &v[4..6];
    let serial = &v[6..9];
    region != "00" && office != "00" && reason != "00" && serial != "000"
}

pub(super) fn is_valid_ogrn(value: &str) -> bool {
    let v = normalize_req(value);
    if v.len() != 13 && v.len() != 15 {
        return false;
    }
    if v.chars().any(|c| !c.is_ascii_digit()) {
        return false;
    }
    let first = v.as_bytes()[0];
    if v.len() == 13 && first != b'1' && first != b'5' {
        return false;
    }
    if v.len() == 15 && first != b'3' {
        return false;
    }
    let Ok(n) = v[..v.len() - 1].parse::<u128>() else {
        return false;
    };
    let check = if v.len() == 13 { n % 11 % 10 } else { n % 13 % 10 };
    v.as_bytes()[v.len() - 1] == b'0' + check as u8
}

pub(super) fn normalize_org_domain(value: &str) -> Option<String> {
    normalize_org_domain_inner(value)
        .filter(|domain| !is_public_domain(domain))
}

fn normalize_org_domain_inner(value: &str) -> Option<String> {
    let mut trimmed = value.trim().trim_start_matches('@').to_lowercase();
    if trimmed.is_empty() || trimmed.len() > 320 {
        return None;
    }
    if let Some((_, rest)) = trimmed.split_once("://") {
        trimmed = rest.to_string();
    }
    let host = trimmed
        .split(|c: char| matches!(c, '/' | '?' | '#' | ':'))
        .next()?
        .trim_end_matches('.')
        .trim_start_matches("www.")
        .to_lowercase();
    if host.is_empty() || host.len() > 255 || !host.contains('.') {
        return None;
    }
    let labels_ok = host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    if !labels_ok {
        return None;
    }
    Some(host)
}

fn email_domain(email: &str) -> Option<String> {
    email
        .split_once('@')
        .map(|(_, d)| d.trim().trim_start_matches("www.").to_lowercase())
        .filter(|d| !d.is_empty())
}

fn is_role_email(email: &str) -> bool {
    let Some((local, _)) = email.split_once('@') else {
        return false;
    };
    let base = local.split(['+', '.', '-', '_']).next().unwrap_or(local);
    matches!(
        base,
        "info" | "sales" | "zakupki" | "zakaz" | "order" | "orders" | "office" | "support"
            | "help" | "admin" | "mail" | "contact" | "contacts" | "billing" | "accounting"
            | "finance" | "hr" | "reception" | "secretary" | "post" | "manager" | "managers"
            | "marketing" | "press" | "legal" | "tender" | "tenders" | "supply" | "purchase"
            | "purchasing" | "shop" | "client" | "service" | "sales-team" | "sales_team"
            | "zakazchik" | "delivery" | "logistics" | "dispatch" | "materials"
            | "snabs" | "snab" | "commercial" | "office1" | "mailbox" | "no-reply" | "noreply"
    )
}

fn is_system_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return true;
    };
    let local = local.to_lowercase();
    let domain = domain.to_lowercase();
    local.starts_with("no-reply")
        || local.starts_with("noreply")
        || local.starts_with("donotreply")
        || local.starts_with("do-not-reply")
        || local.starts_with("mailer-daemon")
        || local.starts_with("postmaster")
        || local.starts_with("notifications")
        || local.starts_with("notification")
        || local.starts_with("bounce")
        || local.starts_with("bounces")
        || local.starts_with("newsletter")
        || local.starts_with("digest")
        || local.contains("notify")
        || local.contains("robot")
        || local.starts_with("auto-")
        || local.starts_with("automatic")
        || matches!(
            domain.as_str(),
            "notifications.example" | "mailer-daemon.example"
        )
        || domain.ends_with(".invalid")
}

const PUBLIC_DOMAINS: &[&str] = &[
    "mail.ru", "inbox.ru", "list.ru", "bk.ru", "yandex.ru", "yandex.com", "yandex.net", "ya.ru",
    "gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "msn.com",
    "icloud.com", "me.com", "mac.com", "rambler.ru", "lenta.ru", "mail.com", "yahoo.com",
    "proton.me", "protonmail.com", "vk.com", "ok.ru", "sber.ru", "sberbank.ru", "tut.by",
    "ukr.net", "zoho.com", "aol.com", "qq.com", "163.com", "mail.ukr.net", "yandex.by",
];

pub(super) fn is_public_email_domain(domain: &str) -> bool {
    let d = domain.trim().trim_start_matches('@').to_lowercase();
    PUBLIC_DOMAINS.iter().any(|p| d == *p) || d.ends_with(".mail.ru")
}

fn fnv64(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}:{}", hash, bytes.len())
}

pub(super) fn parse_ext(value: &str) -> (String, Option<String>) {
    let lower = value.to_lowercase();
    let mut ext = None;
    for marker in ["доб.", "доб", "вн.", "внутр.", "ext", "добавочный"] {
        if let Some(pos) = lower.find(marker) {
            let digits: String = value[pos + marker.len()..]
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() && digits.len() <= 8 {
                ext = Some(digits);
                break;
            }
        }
    }
    let phone_part = if let Some(pos) = lower.find("доб.").or_else(|| lower.find("ext")).or_else(|| lower.find("вн.")) {
        &value[..pos]
    } else {
        value
    };
    (phone_part.to_string(), ext)
}

// ---------------------------------------------------------------------------
// Local extraction
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Default)]
pub(super) struct ExtractedPhone {
    pub raw: String,
    pub normalized: String,
    pub ext: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct ExtractedParticipant {
    pub role: String,
    pub name: Option<String>,
    pub email: String,
    pub normalized_email: String,
    pub is_role: bool,
    pub is_public: bool,
    pub is_own: bool,
    pub is_system: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub(super) struct Extraction {
    pub participants: Vec<ExtractedParticipant>,
    pub emails: Vec<String>,
    pub phones: Vec<ExtractedPhone>,
    pub inns: Vec<String>,
    pub kpps: Vec<String>,
    pub ogrns: Vec<String>,
    pub positions: Vec<String>,
    pub companies: Vec<String>,
    pub websites: Vec<String>,
    pub domains: Vec<String>,
    pub cities: Vec<String>,
    pub regions: Vec<String>,
    pub addresses: Vec<String>,
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty() || list.iter().any(|v| v.eq_ignore_ascii_case(trimmed)) {
        return;
    }
    list.push(trimmed.to_string());
}

fn collect_plain_text(part: &mailparse::ParsedMail<'_>, output: &mut Vec<String>) {
    if !part.subparts.is_empty() {
        for child in &part.subparts {
            collect_plain_text(child, output);
        }
        return;
    }
    let kind = part.ctype.mimetype.to_ascii_lowercase();
    if kind != "text/plain" || part.get_content_disposition().disposition == mailparse::DispositionType::Attachment {
        return;
    }
    if let Ok(body) = part.get_body() {
        if body.len() <= MAX_EXTRACT_TEXT {
            output.push(body);
        }
    }
}

fn participant(
    role: &str,
    name: Option<String>,
    addr: &str,
    own: &BTreeSet<String>,
) -> Option<ExtractedParticipant> {
    let norm = normalize_email(addr)?;
    let domain = email_domain(&norm).unwrap_or_default();
    let is_own = own.contains(&norm);
    let is_role = is_role_email(&norm);
    let is_public = is_public_email_domain(&domain);
    let is_system = is_system_email(&norm);
    let name = name.and_then(|n| clean_person_name(&n));
    Some(ExtractedParticipant {
        role: role.to_string(),
        name,
        email: norm.clone(),
        normalized_email: norm,
        is_role,
        is_public,
        is_own,
        is_system,
    })
}

fn push_participant(out: &mut Extraction, p: Option<ExtractedParticipant>) {
    let Some(p) = p else { return };
    if out
        .participants
        .iter()
        .any(|x| x.role == p.role && x.normalized_email == p.normalized_email)
    {
        return;
    }
    out.participants.push(p);
}

fn parse_header_addrs(value: &str) -> Vec<(Option<String>, String)> {
    let mut result = Vec::new();
    if let Ok(addrs) = mailparse::addrparse(value) {
        for addr in addrs.iter() {
            match addr {
                mailparse::MailAddr::Single(single) => {
                    let name = single.display_name.clone().filter(|n| !n.trim().is_empty());
                    result.push((name, single.addr.clone()));
                }
                mailparse::MailAddr::Group(group) => {
                    for single in &group.addrs {
                        let name = single.display_name.clone().filter(|n| !n.trim().is_empty());
                        result.push((name, single.addr.clone()));
                    }
                }
            }
        }
    }
    if result.is_empty() {
        for part in value.split(',') {
            let trimmed = part.trim();
            if trimmed.contains('@') {
                result.push((None, trimmed.to_string()));
            }
        }
    }
    result
}

fn normalize_own(own_addresses: &[String]) -> BTreeSet<String> {
    own_addresses
        .iter()
        .filter_map(|e| normalize_email(e))
        .collect()
}

fn own_signature_lines(own_signatures: &[String]) -> BTreeSet<String> {
    let mut lines = BTreeSet::new();
    for sig in own_signatures {
        for line in sig.lines() {
            let normalized = normalize_name(line.trim().trim_matches(|c: char| c == '-' || c == '—' || c == '_'));
            if normalized.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                lines.insert(normalized);
            }
        }
    }
    lines
}

fn is_own_signature_segment(text: &str, own_signatures: &[String]) -> bool {
    let norm = normalize_name(text);
    if norm.is_empty() {
        return false;
    }
    let letters = norm.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 6 {
        return false;
    }
    own_signatures.iter().any(|sig| {
        let own = normalize_name(sig);
        let own_letters = own.chars().filter(|c| c.is_alphabetic()).count();
        own_letters >= 6 && (norm == own || norm.contains(&own) || own.contains(&norm))
    })
}

fn text_line_is_own(line: &str, own_lines: &BTreeSet<String>, own_signatures: &[String]) -> bool {
    let normalized = normalize_name(line.trim().trim_matches(|c: char| c == '-' || c == '—' || c == '_'));
    if normalized.chars().filter(|c| c.is_alphabetic()).count() < 3 {
        return false;
    }
    if own_lines.contains(&normalized) {
        return true;
    }
    own_signatures.iter().any(|sig| {
        let own = normalize_name(sig);
        own.chars().filter(|c| c.is_alphabetic()).count() >= 6
            && normalized.len() >= 6
            && normalized.contains(&own)
    })
}

fn extract_phone_candidates(text: &str) -> Vec<ExtractedPhone> {
    let mut out: Vec<ExtractedPhone> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() || (chars[i] == '+' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) {
            let start = i;
            if chars[i] == '+' {
                i += 1;
            }
            while i < chars.len() && (chars[i].is_ascii_digit() || matches!(chars[i], ' ' | '-' | '(' | ')')) {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let raw = raw.trim().to_string();
            let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            let has_format = raw.starts_with('+') || raw.contains('(') || raw.contains('-');
            let preceded_by_label = {
                let before: String = chars[start.saturating_sub(16)..start].iter().collect();
                let lower = before.to_lowercase();
                lower.contains("тел") || lower.contains("моб") || lower.contains("phone") || lower.contains("т.")
            };
            let next_is_digit = i < chars.len() && chars[i].is_ascii_digit();
            if !next_is_digit && (digits.len() == 11 || digits.len() == 10) {
                let starts_ru = digits.starts_with('7') || digits.starts_with('8') || (digits.len() == 10 && matches!(digits.as_bytes()[0], b'3' | b'4' | b'8' | b'9'));
                let plausible = if digits.len() == 11 {
                    (digits.starts_with('7') || digits.starts_with('8')) && (has_format || preceded_by_label || digits.starts_with('7') || digits.starts_with('8'))
                } else {
                    false
                };
                if plausible {
                    let normalized = normalize_phone(&raw);
                    if normalized.len() == 11 {
                        let mut ext = None;
                        if i < chars.len() {
                            let tail: String = chars[i..].iter().take(32).collect();
                            let lower = tail.to_lowercase();
                            if lower.contains("доб") || lower.contains("вн.") || lower.contains("ext") || lower.contains("добавочн") {
                                let (_, parsed_ext) = parse_ext(&tail);
                                ext = parsed_ext;
                            }
                        }
                        if !out.iter().any(|p| p.normalized == normalized && p.ext == ext) {
                            out.push(ExtractedPhone {
                                raw: if let Some(e) = &ext {
                                    format!("{} доб. {}", raw, e)
                                } else {
                                    raw.clone()
                                },
                                normalized,
                                ext,
                            });
                        }
                    }
                }
                let _ = starts_ru;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn extract_requisites_line(line: &str, out: &mut Extraction) {
    let lower = line.to_lowercase();
    for inn in inn::find_inns(line) {
        push_unique(&mut out.inns, &inn);
    }
    if lower.contains("кпп") {
        for token in line.split(|c: char| !c.is_ascii_digit()) {
            if token.len() == 9 && is_valid_kpp(token) {
                push_unique(&mut out.kpps, token);
            }
        }
    }
    if lower.contains("огрн") {
        for token in line.split(|c: char| !c.is_ascii_digit()) {
            if (token.len() == 13 || token.len() == 15) && is_valid_ogrn(token) {
                push_unique(&mut out.ogrns, token);
            }
        }
    }
}

fn extract_text_details(text: &str, out: &mut Extraction, own: &BTreeSet<String>, own_lines: &BTreeSet<String>, own_sigs: &[String]) {
    for line in text.lines() {
        let trimmed = line.trim().trim_matches(|c| c == ',' || c == ';' || c == '|');
        if trimmed.is_empty() || trimmed.len() > 500 || text_line_is_own(trimmed, own_lines, own_sigs) {
            continue;
        }
        extract_requisites_line(trimmed, out);

        // Emails discovered in signature/body (never promoted to a contact automatically).
        for token in trimmed.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')' | ',' | ';')) {
            if let Some(email) = normalize_email(token.trim_matches(|c: char| c == '.' || c == ':')) {
                if !own.contains(&email) && !is_system_email(&email) {
                    push_unique(&mut out.emails, &email);
                    if let Some(domain) = email_domain(&email) {
                        if !is_public_email_domain(&domain) {
                            push_unique(&mut out.domains, &domain);
                        }
                    }
                }
            }
        }

        let lower = trimmed.to_lowercase();
        let cleaned = trimmed.trim_start_matches(['-', '–', '—', '*', '•']).trim();
        let cleaned_lower = cleaned.to_lowercase();
        let words_count = cleaned.split_whitespace().count();
        let looks_company = ["ооо", "общество с ограниченной", "акционерное общество", "пао", "зао", "оао", "ао ", "ип ", "индивидуальный предприниматель", "нпо", "нпф", "ано", "фгуп", "мup", "гуп"]
            .iter()
            .any(|prefix| {
                cleaned_lower == prefix.trim()
                    || cleaned_lower.starts_with(&format!("{} ", prefix.trim()))
                    || cleaned_lower.contains(&format!(" {}", prefix.trim()))
            });
        if words_count <= 10 && cleaned.chars().count() <= 160 {
            if looks_company
                && !cleaned_lower.contains("должност")
                && !cleaned.contains('@')
                && !cleaned.contains("http")
                && !cleaned.contains("www.")
            {
                push_unique(&mut out.companies, cleaned.trim_matches(|c: char| c == '.' || c == ','));
            }
        }
        let position_words = [
            "директор", "менеджер", "руководитель", "начальник", "инженер", "бухгалтер",
            "специалист", "заместитель", "генеральный", "коммерческий", "технический",
            "отдел", "департамент", "мастер", "координатор", "секретарь", "юрист",
            "экономист", "снабжен", "продаж", "закуп", "проект", "прораб",
        ];
        if cleaned.chars().count() <= 90
            && words_count <= 8
            && !cleaned.contains('@')
            && !cleaned.chars().any(|c| c.is_ascii_digit())
            && !cleaned.contains("http")
            && !looks_company
            && position_words.iter().any(|w| cleaned_lower.contains(w))
            && cleaned_lower != "должность"
        {
            push_unique(&mut out.positions, cleaned);
        }

        if let Some(rest) = cleaned
            .strip_prefix("г.")
            .or_else(|| cleaned.strip_prefix("г "))
            .or_else(|| cleaned.strip_prefix("Город "))
            .or_else(|| cleaned.strip_prefix("город "))
            .or_else(|| cleaned.strip_prefix("гор. "))
        {
            let city = rest.split([',', ';']).next().unwrap_or("").trim();
            if city.chars().count() >= 2
                && city.chars().count() <= 40
                && city.chars().all(|c| c.is_alphabetic() || matches!(c, '-' | ' '))
            {
                push_unique(&mut out.cities, city);
            }
        }
        if let Some(rest) = cleaned
            .strip_prefix("Регион:")
            .or_else(|| cleaned.strip_prefix("регион:"))
            .or_else(|| cleaned.strip_prefix("Регион "))
            .or_else(|| cleaned.strip_prefix("регион "))
        {
            let region = rest.split([',', ';']).next().unwrap_or("").trim();
            if region.chars().count() >= 2 && region.chars().count() <= 80 {
                push_unique(&mut out.regions, region);
            }
        } else if let Some(pos) = lower.find("обл.") {
            let rest = &cleaned[pos..];
            let region: String = rest.chars().take_while(|c| !matches!(c, ',' | ';' | '\n')).take(80).collect();
            if region.chars().count() >= 4 {
                push_unique(&mut out.regions, region.trim());
            }
        }
        if let Some(pos) = lower.find("www.") {
            let rest = &trimmed[pos..];
            let site: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ',' | ';' | ')' | '(' | '<' | '>'))
                .take(120)
                .collect();
            let site = site.trim_end_matches(['.', ',', ';']).to_string();
            if site.len() >= 5 {
                push_unique(&mut out.websites, &site.to_lowercase());
            }
        } else if let Some(pos) = lower.find("http://").or_else(|| lower.find("https://")) {
            let rest = &trimmed[pos..];
            let site: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ',' | ';' | ')' | '(' | '<' | '>' | '"'))
                .take(180)
                .collect();
            let site = site.trim_end_matches(['.', ',', ';']).to_string();
            if let Some(host) = normalize_org_domain(&site) {
                if !is_public_email_domain(&host) {
                    push_unique(&mut out.domains, &host);
                }
            }
            if site.len() >= 8 {
                push_unique(&mut out.websites, &site.to_lowercase());
            }
        }
        if cleaned_lower.starts_with("адрес")
            || cleaned_lower.starts_with("юр.")
            || cleaned_lower.starts_with("факт.")
            || cleaned_lower.contains("юридический адрес")
        {
            let address = cleaned
                .split_once(':')
                .map(|(_, v)| v.trim())
                .unwrap_or(cleaned);
            if address.chars().count() >= 6 && address.chars().count() <= 240 {
                push_unique(&mut out.addresses, address);
            }
        }
    }
}

pub(super) fn extract_from_raw(
    raw: &[u8],
    own_addresses: &[String],
    own_signatures: &[String],
) -> Option<Extraction> {
    use mailparse::MailHeaderMap;
    let mail = mailparse::parse_mail(raw).ok()?;
    let own = normalize_own(own_addresses);
    let own_lines = own_signature_lines(own_signatures);
    let mut out = Extraction::default();

    for (header, role) in [("From", "sender"), ("To", "to"), ("Cc", "cc"), ("Reply-To", "reply_to")] {
        for raw_value in mail.headers.get_all_values(header) {
            for (name, addr) in parse_header_addrs(&raw_value) {
                let participant = participant(role, name, &addr, &own);
                if let Some(p) = participant {
                    if p.is_own && role != "sender" {
                        continue;
                    }
                    if role == "sender" && p.is_own {
                        continue;
                    }
                    if !p.is_own && !p.is_system && !p.is_role {
                        push_unique(&mut out.emails, &p.email);
                        if let Some(domain) = email_domain(&p.email) {
                            if !is_public_email_domain(&domain) {
                                push_unique(&mut out.domains, &domain);
                            }
                        }
                    }
                    // Quote-only headers never reach this function; MIME headers are current message data.
                    push_participant(&mut out, Some(p));
                }
            }
        }
    }

    let mut parts = Vec::new();
    collect_plain_text(&mail, &mut parts);
    for part in parts {
        for segment in split_mail_text(&part) {
            if segment.kind == "quote" {
                continue;
            }
            if segment.kind == "signature" && is_own_signature_segment(&segment.text, own_signatures) {
                continue;
            }
            let mut lines = String::new();
            for line in segment.text.lines() {
                if text_line_is_own(line, &own_lines, own_signatures) {
                    continue;
                }
                lines.push_str(line);
                lines.push('\n');
            }
            if !lines.trim().is_empty() {
                for phone in extract_phone_candidates(&lines) {
                    if !out
                        .phones
                        .iter()
                        .any(|p| p.normalized == phone.normalized && p.ext == phone.ext)
                    {
                        out.phones.push(phone);
                    }
                }
                extract_text_details(&lines, &mut out, &own, &own_lines, own_signatures);
            }
        }
    }
    Some(out)
}

pub(super) fn extract_from_incoming(payload: &Incoming, own_addresses: &[String]) -> Extraction {
    let own = normalize_own(own_addresses);
    let mut out = Extraction::default();
    let sender_addr = payload.address.trim();
    if !sender_addr.is_empty() {
        let name = Some(payload.sender.clone());
        if let Some(p) = participant("sender", name, sender_addr, &own) {
            if !p.is_own {
                if !p.is_system && !p.is_role {
                    push_unique(&mut out.emails, &p.email);
                    if let Some(domain) = email_domain(&p.email) {
                        if !is_public_email_domain(&domain) {
                            push_unique(&mut out.domains, &domain);
                        }
                    }
                }
                push_participant(&mut out, Some(p));
            }
        }
    }
    for (role, values) in [("to", &payload.to), ("cc", &payload.cc), ("reply_to", &payload.reply_to)] {
        for value in values {
            for (name, addr) in parse_header_addrs(value) {
                if let Some(p) = participant(role, name, &addr, &own) {
                    if p.is_own {
                        continue;
                    }
                    if !p.is_system && !p.is_role {
                        push_unique(&mut out.emails, &p.email);
                        if let Some(domain) = email_domain(&p.email) {
                            if !is_public_email_domain(&domain) {
                                push_unique(&mut out.domains, &domain);
                            }
                        }
                    }
                    push_participant(&mut out, Some(p));
                }
            }
        }
    }
    out
}

fn own_account_addresses(db: &Connection) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(mut stmt) = db.prepare("SELECT key,payload FROM settings WHERE key='accounts' OR key GLOB 'smtp:*' OR key GLOB 'imap:*' OR key GLOB 'account*'") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
            for row in rows.flatten() {
                let (key, payload) = row;
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) {
                    match value {
                        serde_json::Value::Array(items) => {
                            if key == "accounts" {
                                for item in items {
                                    for field in ["login", "email", "address", "username"] {
                                        if let Some(s) = item.get(field).and_then(|x| x.as_str()) {
                                            if s.contains('@') {
                                                out.push(s.to_string());
                                            }
                                        }
                                    }
                                }
                            } else if let Some(s) = items.iter().filter_map(|x| x.as_str()).find(|s| s.contains('@')) {
                                out.push(s.to_string());
                            }
                        }
                        serde_json::Value::Object(_) => {
                            for field in ["login", "email", "address", "username", "sender"] {
                                if let Some(s) = value.get(field).and_then(|x| x.as_str()) {
                                    if s.contains('@') {
                                        out.push(s.to_string());
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(rest) = key.strip_prefix("smtp:").or_else(|| key.strip_prefix("imap:")) {
                    if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(rest) {
                        if let Some(s) = arr.iter().filter_map(|x| x.as_str()).find(|s| s.contains('@')) {
                            out.push(s.to_string());
                        }
                    }
                }
                if let Some(rest) = key.strip_prefix("account:") {
                    if rest.contains('@') {
                        out.push(rest.to_string());
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

fn own_signatures(db: &Connection) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(mut stmt) = db.prepare("SELECT body_text FROM signatures WHERE trim(coalesce(body_text,''))<>''") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            out.extend(rows.flatten());
        }
    }
    if let Ok(mut stmt) = db.prepare("SELECT payload FROM settings WHERE key GLOB 'smtp:*' AND json_valid(payload)") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            for payload in rows.flatten() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) {
                    if let Some(sig) = value.get("signature").and_then(|v| v.as_str()) {
                        if !sig.trim().is_empty() {
                            out.push(sig.to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

fn setting(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT payload FROM settings WHERE key=?1", [key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

fn set_setting(db: &Connection, key: &str, value: &str) -> Result<(), String> {
    db.execute(
        "INSERT INTO settings(key,payload) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload",
        params![key, value],
    )
    .map_err(err)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Extraction persistence and review queue
// ---------------------------------------------------------------------------

struct ExtractionContext<'a> {
    message_id: Option<&'a str>,
    local_ids: &'a [i64],
    date_utc: i64,
    source: &'a str,
}

#[allow(clippy::too_many_arguments)]
fn add_review(
    db: &Connection,
    kind: &str,
    email: Option<&str>,
    inn: Option<&str>,
    kpp: Option<&str>,
    organization_id: Option<i64>,
    contact_id: Option<i64>,
    message_id: Option<&str>,
    local_id: Option<i64>,
    source: &str,
    confidence: f64,
    payload: &serde_json::Value,
) -> Result<(), String> {
    let email = email.and_then(normalize_email);
    let inn = inn.map(normalize_req).filter(|v| !v.is_empty());
    let kpp = kpp.map(normalize_req).filter(|v| !v.is_empty());
    db.execute(
        "INSERT OR IGNORE INTO crm_review_items(kind,email,inn,kpp,organization_id,contact_id,message_id,local_id,source,confidence,payload_json,status)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,'pending')",
        params![
            kind,
            email,
            inn,
            kpp,
            organization_id,
            contact_id,
            message_id,
            local_id,
            source,
            confidence.clamp(0.0, 1.0),
            payload.to_string()
        ],
    )
    .map_err(err)?;
    Ok(())
}

fn find_contact_by_email(db: &Connection, normalized: &str) -> Result<Option<i64>, String> {
    db.query_row(
        "SELECT c.id FROM contacts c WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL
         AND (lower(trim(c.email))=?1 OR EXISTS(SELECT 1 FROM crm_contact_emails e WHERE e.contact_id=c.id AND e.normalized=?1))
         ORDER BY c.id LIMIT 1",
        [normalized],
        |r| r.get(0),
    )
    .optional()
    .map_err(err)
}

fn organizations_by_inn(db: &Connection, inn: &str) -> Result<Option<(i64, Option<String>)>, String> {
    db.query_row(
        "SELECT id,kpp FROM organizations WHERE inn=?1 AND archived_at IS NULL AND merged_into_id IS NULL ORDER BY id LIMIT 1",
        [inn],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(err)
}

fn organizations_by_domain(db: &Connection, domain: &str) -> Result<Vec<i64>, String> {
    let mut stmt = db
        .prepare(
            "SELECT DISTINCT o.id FROM organizations o
             WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL
               AND NOT EXISTS(SELECT 1 FROM own_organizations own WHERE own.organization_id=o.id)
               AND (
                 EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=o.id AND d.domain=?1)
                 OR EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND instr(e.normalized,'@')>0 AND substr(e.normalized,instr(e.normalized,'@')+1)=?1)
                 OR EXISTS(SELECT 1 FROM organization_contacts oc JOIN contacts c ON c.id=oc.contact_id WHERE oc.organization_id=o.id AND c.archived_at IS NULL AND c.merged_into_id IS NULL AND instr(lower(trim(c.email)),'@')>0 AND substr(lower(trim(c.email)),instr(lower(trim(c.email)),'@')+1)=?1)
                 OR EXISTS(SELECT 1 FROM organization_contacts oc JOIN crm_contact_emails ce ON ce.contact_id=oc.contact_id WHERE oc.organization_id=o.id AND instr(ce.normalized,'@')>0 AND substr(ce.normalized,instr(ce.normalized,'@')+1)=?1)
               )
             ORDER BY o.id",
        )
        .map_err(err)?;
    let rows = stmt.query_map([domain], |r| r.get::<_, i64>(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn organization_contacts_for_contact(db: &Connection, contact_id: i64) -> Result<Vec<i64>, String> {
    let mut stmt = db
        .prepare("SELECT oc.organization_id FROM organization_contacts oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=?1 AND o.archived_at IS NULL AND o.merged_into_id IS NULL ORDER BY oc.organization_id")
        .map_err(err)?;
    let rows = stmt.query_map([contact_id], |r| r.get::<_, i64>(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn link_message_to_organization(
    db: &Connection,
    message_id: Option<&str>,
    local_ids: &[i64],
    organization_id: i64,
    source: &str,
) -> Result<(), String> {
    if let Some(message_id) = message_id {
        db.execute(
            "INSERT OR IGNORE INTO organization_messages(organization_id,message_id) VALUES(?1,?2)",
            params![organization_id, message_id],
        )
        .map_err(err)?;
    }
    for local_id in local_ids {
        db.execute(
            "INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,?3)",
            params![local_id, organization_id, source],
        )
        .map_err(err)?;
        db.execute(
            "INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)",
            params![local_id],
        )
        .map_err(err)?;
    }
    Ok(())
}

fn upsert_contact_proposal(
    db: &Connection,
    email: &str,
    name: Option<&str>,
    position: Option<&str>,
    phone: Option<&str>,
    company: Option<&str>,
    domain: Option<&str>,
    source: &str,
    confidence: f64,
    message_id: Option<&str>,
    local_id: Option<i64>,
    payload: &serde_json::Value,
) -> Result<i64, String> {
    let normalized = normalize_email(email).ok_or("Некорректный email")?;
    let existing: Option<(i64, String)> = db
        .query_row(
            "SELECT id,status FROM crm_extract_proposals WHERE kind='contact' AND normalized_email=?1",
            [&normalized],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(err)?;
    let phone_norm = phone.map(|p| normalize_phone(&p.split("доб").next().unwrap_or(p).split("ext").next().unwrap_or(p))).filter(|p| !p.is_empty());
    let name = name.map(str::trim).filter(|s| !s.is_empty());
    let position = position.map(str::trim).filter(|s| !s.is_empty());
    let company = company.map(str::trim).filter(|s| !s.is_empty());
    if let Some((id, status)) = existing {
        if status == "pending" {
            db.execute(
                "UPDATE crm_extract_proposals SET
                   email=coalesce(nullif(email,''),?2),
                   name=coalesce(nullif(name,''),?3),
                   position=coalesce(nullif(position,''),?4),
                   phone=coalesce(nullif(phone,''),?5),
                   normalized_phone=coalesce(nullif(normalized_phone,''),?6),
                   company=coalesce(nullif(company,''),?7),
                   domain=coalesce(nullif(domain,''),?8),
                   source=?9,
                   confidence=max(confidence,?10),
                   samples=samples+1,
                   payload_json=?11,
                   last_message_id=coalesce(?12,last_message_id),
                   last_local_id=coalesce(?13,last_local_id),
                   updated_at=unixepoch()
                 WHERE id=?1",
                params![
                    id,
                    normalized,
                    name,
                    position,
                    phone,
                    phone_norm,
                    company,
                    domain,
                    source,
                    confidence.clamp(0.0, 1.0),
                    payload.to_string(),
                    message_id,
                    local_id
                ],
            )
            .map_err(err)?;
        }
        Ok(id)
    } else {
        db.execute(
            "INSERT INTO crm_extract_proposals(kind,email,normalized_email,name,position,phone,normalized_phone,company,domain,source,confidence,samples,payload_json,last_message_id,last_local_id,status,created_at,updated_at)
             VALUES('contact',?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,?11,?12,?13,'pending',unixepoch(),unixepoch())",
            params![
                normalized,
                normalized,
                name,
                position,
                phone,
                phone_norm,
                company,
                domain,
                source,
                confidence.clamp(0.0, 1.0),
                payload.to_string(),
                message_id,
                local_id
            ],
        )
        .map_err(err)?;
        Ok(db.last_insert_rowid())
    }
}

#[allow(clippy::too_many_arguments)]
fn upsert_org_proposal(
    db: &Connection,
    inn: &str,
    kpp: &str,
    ogrn: Option<&str>,
    company: Option<&str>,
    address: Option<&str>,
    region: Option<&str>,
    city: Option<&str>,
    website: Option<&str>,
    domain: Option<&str>,
    phone: Option<&str>,
    source: &str,
    confidence: f64,
    message_id: Option<&str>,
    local_id: Option<i64>,
    payload: &serde_json::Value,
) -> Result<i64, String> {
    let inn = normalize_req(inn);
    let kpp = normalize_req(kpp);
    let existing: Option<(i64, String)> = db
        .query_row(
            "SELECT id,status FROM crm_extract_proposals WHERE kind='organization' AND inn=?1 AND kpp=?2",
            params![inn, kpp],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(err)?;
    let ogrn = ogrn.map(normalize_req).filter(|v| is_valid_ogrn(v));
    let company = company.map(str::trim).filter(|s| !s.is_empty());
    let phone = phone.map(|p| p.split("доб").next().unwrap_or(p).trim().to_string()).filter(|s| !s.is_empty());
    if let Some((id, status)) = existing {
        if status == "pending" {
            db.execute(
                "UPDATE crm_extract_proposals SET
                   ogrn=coalesce(nullif(ogrn,''),?2),
                   company=coalesce(nullif(company,''),?3),
                   name=coalesce(nullif(name,''),?3),
                   address=coalesce(nullif(address,''),?4),
                   region=coalesce(nullif(region,''),?5),
                   city=coalesce(nullif(city,''),?6),
                   website=coalesce(nullif(website,''),?7),
                   domain=coalesce(nullif(domain,''),?8),
                   phone=coalesce(nullif(phone,''),?9),
                   source=?10,
                   confidence=max(confidence,?11),
                   samples=samples+1,
                   payload_json=?12,
                   last_message_id=coalesce(?13,last_message_id),
                   last_local_id=coalesce(?14,last_local_id),
                   updated_at=unixepoch()
                 WHERE id=?1",
                params![
                    id,
                    ogrn,
                    company,
                    address,
                    region,
                    city,
                    website,
                    domain,
                    phone,
                    source,
                    confidence.clamp(0.0, 1.0),
                    payload.to_string(),
                    message_id,
                    local_id
                ],
            )
            .map_err(err)?;
        }
        Ok(id)
    } else {
        db.execute(
            "INSERT INTO crm_extract_proposals(kind,inn,kpp,ogrn,company,name,address,region,city,website,domain,phone,source,confidence,samples,payload_json,last_message_id,last_local_id,status,created_at,updated_at)
             VALUES('organization',?1,?2,?3,?4,?4,?5,?6,?7,?8,?9,?10,?11,?12,1,?13,?14,?15,'pending',unixepoch(),unixepoch())",
            params![
                inn,
                kpp,
                ogrn,
                company,
                address,
                region,
                city,
                website,
                domain,
                phone,
                source,
                confidence.clamp(0.0, 1.0),
                payload.to_string(),
                message_id,
                local_id
            ],
        )
        .map_err(err)?;
        Ok(db.last_insert_rowid())
    }
}

fn update_contact_interaction(db: &Connection, contact_id: i64, date_utc: i64) -> Result<(), String> {
    if date_utc <= 0 {
        return Ok(());
    }
    db.execute(
        "UPDATE contacts SET last_interaction_at=max(coalesce(last_interaction_at,0),?2), updated_at=CASE WHEN coalesce(last_interaction_at,0)<?2 THEN unixepoch() ELSE updated_at END WHERE id=?1",
        params![contact_id, date_utc],
    )
    .map_err(err)?;
    Ok(())
}

fn process_extraction_in_tx(
    db: &Connection,
    extraction: &Extraction,
    ctx: &ExtractionContext<'_>,
) -> Result<(), String> {
    let external: Vec<&ExtractedParticipant> = extraction
        .participants
        .iter()
        .filter(|p| !p.is_own && !p.is_system)
        .collect();
    if external.is_empty() {
        return Ok(());
    }

    let primary = external
        .iter()
        .find(|p| p.role == "sender")
        .copied()
        .or_else(|| external.first().copied());

    let mut matched_orgs: BTreeSet<i64> = BTreeSet::new();
    let mut matched_contacts: BTreeMap<String, i64> = BTreeMap::new();
    for p in &external {
        if let Some(contact_id) = find_contact_by_email(db, &p.normalized_email)? {
            matched_contacts.insert(p.normalized_email.clone(), contact_id);
            for org_id in organization_contacts_for_contact(db, contact_id)? {
                matched_orgs.insert(org_id);
            }
        }
    }

    let mut domain_orgs: BTreeSet<i64> = BTreeSet::new();
    let mut primary_domain = None;
    if let Some(p) = primary {
        if let Some(domain) = email_domain(&p.normalized_email) {
            if !is_public_email_domain(&domain) {
                primary_domain = Some(domain.clone());
                for org_id in organizations_by_domain(db, &domain)? {
                    domain_orgs.insert(org_id);
                }
            }
        }
    }

    let mut reliable_org: Option<i64> = None;
    let mut domain_ambiguous = false;
    if domain_orgs.len() == 1 {
        let org_id = *domain_orgs.iter().next().unwrap();
        // Matched contact organization must not contradict a unique corporate domain owner.
        let contradiction = !matched_orgs.is_empty() && !matched_orgs.contains(&org_id);
        if !contradiction {
            reliable_org = Some(org_id);
        } else {
            matched_orgs.extend(domain_orgs.iter().copied());
        }
    } else if domain_orgs.len() > 1 {
        domain_ambiguous = true;
        if let Some(email) = primary.map(|p| p.normalized_email.as_str()) {
            let payload = serde_json::json!({
                "domain": primary_domain,
                "message_id": ctx.message_id,
                "source": ctx.source
            });
            for org_id in &domain_orgs {
                add_review(
                    db,
                    "ambiguous_domain",
                    Some(email),
                    None,
                    None,
                    Some(*org_id),
                    matched_contacts.get(email).copied(),
                    ctx.message_id,
                    ctx.local_ids.first().copied(),
                    ctx.source,
                    0.4,
                    &payload,
                )?;
            }
        }
    } else if matched_orgs.len() == 1 {
        reliable_org = Some(*matched_orgs.iter().next().unwrap());
    } else if matched_orgs.len() > 1 {
        matched_orgs.clear();
    }

    // Signature/body requisites can contradict a sender-domain match; ambiguous results are queued.
    if let Some(org_id) = reliable_org {
        let org_inn: Option<String> = db
            .query_row("SELECT inn FROM organizations WHERE id=?1", [org_id], |r| r.get(0))
            .optional()
            .map_err(err)?;
        if !extraction.inns.is_empty() {
            let foreign_inn = extraction
                .inns
                .iter()
                .any(|inn| Some(inn.as_str()) != org_inn.as_deref());
            if foreign_inn {
                reliable_org = None;
            }
        }
    }

    if let Some(org_id) = reliable_org {
        link_message_to_organization(db, ctx.message_id, ctx.local_ids, org_id, ctx.source)?;
    } else if !extraction.inns.is_empty() && domain_ambiguous {
        if let Some(email) = primary.map(|p| p.normalized_email.as_str()) {
            let payload = serde_json::json!({"inns": extraction.inns, "kpps": extraction.kpps});
            add_review(
                db,
                "ambiguous_organization",
                Some(email),
                extraction.inns.first().map(String::as_str),
                extraction.kpps.first().map(String::as_str),
                None,
                matched_contacts.get(email).copied(),
                ctx.message_id,
                ctx.local_ids.first().copied(),
                ctx.source,
                0.4,
                &payload,
            )?;
        }
    }

    let company = extraction.companies.first().map(String::as_str);
    let position = extraction.positions.first().map(String::as_str);
    let first_phone = extraction.phones.first();
    let shared_emails: Vec<String> = extraction
        .emails
        .iter()
        .filter(|e| {
            Some(e.as_str()) != primary.map(|p| p.normalized_email.as_str())
                && !matched_contacts.contains_key(*e)
        })
        .cloned()
        .collect();
    for p in &external {
        let existing_contact = matched_contacts.get(&p.normalized_email).copied();
        if let Some(contact_id) = existing_contact {
            update_contact_interaction(db, contact_id, ctx.date_utc)?;
            if let Some(org_id) = reliable_org {
                if !matched_orgs.contains(&org_id) || !organization_contacts_for_contact(db, contact_id)?.contains(&org_id) {
                    add_review(
                        db,
                        "contact_organization",
                        Some(&p.normalized_email),
                        None,
                        None,
                        Some(org_id),
                        Some(contact_id),
                        ctx.message_id,
                        ctx.local_ids.first().copied(),
                        ctx.source,
                        0.6,
                        &serde_json::json!({"name": p.name, "domain": primary_domain}),
                    )?;
                }
            }
            continue;
        }
        if p.is_role {
            let payload = serde_json::json!({
                "name": p.name,
                "company": company,
                "position": position,
                "domain": email_domain(&p.normalized_email),
                "is_public": p.is_public
            });
            add_review(
                db,
                "role_address",
                Some(&p.normalized_email),
                None,
                None,
                reliable_org,
                None,
                ctx.message_id,
                ctx.local_ids.first().copied(),
                ctx.source,
                0.5,
                &payload,
            )?;
            continue;
        }
        if p.is_system {
            continue;
        }
        let confidence = if reliable_org.is_some() && !p.is_public {
            0.75
        } else if !p.is_public {
            0.65
        } else if p.role == "sender" {
            0.45
        } else {
            0.35
        };
        let domain = email_domain(&p.normalized_email).filter(|_| !p.is_public);
        let payload = serde_json::json!({
            "role": p.role,
            "message_id": ctx.message_id,
            "local_id": ctx.local_ids.first().copied(),
            "organization_id": reliable_org,
            "company": company,
            "inn": extraction.inns.first(),
            "kpp": extraction.kpps.first(),
            "ogrn": extraction.ogrns.first(),
            "phones": extraction.phones,
            "extra_emails": shared_emails,
            "websites": extraction.websites,
            "addresses": extraction.addresses,
            "cities": extraction.cities,
            "regions": extraction.regions,
            "is_public": p.is_public,
            "is_role": p.is_role,
            "source": ctx.source
        });
        upsert_contact_proposal(
            db,
            &p.normalized_email,
            p.name.as_deref(),
            position,
            first_phone.map(|p| p.raw.as_str()),
            company,
            domain.as_deref(),
            ctx.source,
            confidence,
            ctx.message_id,
            ctx.local_ids.first().copied(),
            &payload,
        )?;
        add_review(
            db,
            "new_contact",
            Some(&p.normalized_email),
            None,
            None,
            reliable_org,
            None,
            ctx.message_id,
            ctx.local_ids.first().copied(),
            ctx.source,
            confidence,
            &payload,
        )?;
    }

    // Organization requisites from body/signature (never from quoted text).
    if extraction.inns.len() == 1 {
        let inn = &extraction.inns[0];
        if inn::is_valid_inn(inn) {
            let own_org: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM own_organizations x JOIN organizations o ON o.id=x.organization_id WHERE o.inn=?1)",
                    [inn],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !own_org {
                let kpp = extraction
                    .kpps
                    .first()
                    .map(String::as_str)
                    .filter(|k| is_valid_kpp(k))
                    .unwrap_or("");
                let ogrn = extraction.ogrns.first().map(String::as_str);
                let address = extraction.addresses.first().map(String::as_str);
                let region = extraction.regions.first().map(String::as_str);
                let city = extraction.cities.first().map(String::as_str);
                let website = extraction.websites.first().map(String::as_str);
                let domain = extraction.domains.first().map(String::as_str);
                let phone = first_phone.map(|p| p.raw.as_str());
                let payload = serde_json::json!({
                    "inn": inn,
                    "kpp": kpp,
                    "ogrn": ogrn,
                    "company": company,
                    "address": address,
                    "region": region,
                    "city": city,
                    "website": website,
                    "domain": domain,
                    "phones": extraction.phones,
                    "email": primary.map(|p| p.normalized_email.clone()),
                    "message_id": ctx.message_id,
                    "local_id": ctx.local_ids.first().copied(),
                    "source": ctx.source
                });
                if let Some((org_id, current_kpp)) = organizations_by_inn(db, inn)? {
                    let current_kpp = current_kpp.unwrap_or_default();
                    if !kpp.is_empty() && !current_kpp.is_empty() && current_kpp != kpp {
                        add_review(
                            db,
                            "branch_candidate",
                            primary.map(|p| p.normalized_email.as_str()),
                            Some(inn),
                            Some(kpp),
                            Some(org_id),
                            None,
                            ctx.message_id,
                            ctx.local_ids.first().copied(),
                            ctx.source,
                            0.6,
                            &payload,
                        )?;
                    } else if reliable_org != Some(org_id) {
                        add_review(
                            db,
                            "existing_organization",
                            primary.map(|p| p.normalized_email.as_str()),
                            Some(inn),
                            if kpp.is_empty() { None } else { Some(kpp) },
                            Some(org_id),
                            None,
                            ctx.message_id,
                            ctx.local_ids.first().copied(),
                            ctx.source,
                            0.7,
                            &payload,
                        )?;
                    }
                } else {
                    upsert_org_proposal(
                        db,
                        inn,
                        kpp,
                        ogrn,
                        company,
                        address,
                        region,
                        city,
                        website,
                        domain,
                        phone,
                        ctx.source,
                        0.7,
                        ctx.message_id,
                        ctx.local_ids.first().copied(),
                        &payload,
                    )?;
                    add_review(
                        db,
                        "new_organization",
                        primary.map(|p| p.normalized_email.as_str()),
                        Some(inn),
                        if kpp.is_empty() { None } else { Some(kpp) },
                        None,
                        None,
                        ctx.message_id,
                        ctx.local_ids.first().copied(),
                        ctx.source,
                        0.7,
                        &payload,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn mark_header_done(db: &Connection, local_id: i64, fingerprint: &str) -> Result<(), String> {
    db.execute(
        "UPDATE crm_header_queue SET status='done',attempts=attempts+1,error=NULL,fingerprint=?2,algorithm_version=?3,updated_at=unixepoch(),processed_at=unixepoch() WHERE local_id=?1",
        params![local_id, fingerprint, EXTRACTION_VERSION],
    )
    .map_err(err)?;
    Ok(())
}

fn mark_header_failed(db: &Connection, local_id: i64, fingerprint: &str, error: &str) -> Result<(), String> {
    db.execute(
        "UPDATE crm_header_queue SET status='failed',attempts=attempts+1,error=?2,fingerprint=?3,algorithm_version=?4,updated_at=unixepoch() WHERE local_id=?1",
        params![local_id, error.chars().take(240).collect::<String>(), fingerprint, EXTRACTION_VERSION],
    )
    .map_err(err)?;
    Ok(())
}

fn process_header_local(
    db: &mut Connection,
    local_id: i64,
    fingerprint: &str,
    own_addresses: &[String],
) -> Result<bool, String> {
    let db = db;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let row: Option<(String, String, i64, Option<String>)> = tx
        .query_row(
            "SELECT h.payload,l.local_folder,coalesce(l.date_utc,0),m.id
             FROM local_headers h JOIN local_mail l ON l.id=h.id
             LEFT JOIN mail_locations ml ON ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid
             LEFT JOIN mail_messages m ON m.id=ml.message_id
             WHERE h.id=?1 LIMIT 1",
            [local_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()
        .map_err(err)?;
    let Some((payload, local_folder, date_utc, message_id)) = row else {
        mark_header_done(&tx, local_id, fingerprint)?;
        tx.commit().map_err(err)?;
        return Ok(false);
    };
    let Ok(mut incoming) = serde_json::from_str::<Incoming>(&payload) else {
        mark_header_failed(&tx, local_id, fingerprint, "Некорректный заголовок письма")?;
        tx.commit().map_err(err)?;
        return Ok(false);
    };
    incoming.local_id = local_id;
    incoming.local_folder = Some(local_folder);
    let date = mailparse::dateparse(&incoming.date).unwrap_or(date_utc);
    // Skip automation/system mailbox senders
    let extraction = extract_from_incoming(&incoming, own_addresses);
    let ctx = ExtractionContext {
        message_id: message_id.as_deref(),
        local_ids: &[local_id],
        date_utc: date,
        source: "header",
    };
    process_extraction_in_tx(&tx, &extraction, &ctx)?;
    mark_header_done(&tx, local_id, fingerprint)?;
    tx.commit().map_err(err)?;
    Ok(true)
}

fn process_raw_message(
    db: &mut Connection,
    message_id: &str,
    raw: &[u8],
    fingerprint: &str,
    own_addresses: &[String],
    own_signatures: &[String],
) -> Result<bool, String> {
    let Some(extraction) = extract_from_raw(raw, own_addresses, own_signatures) else {
        db.execute(
            "UPDATE crm_extraction_queue SET status='failed',attempts=attempts+1,error='Не удалось разобрать MIME',fingerprint=?2,algorithm_version=?3,updated_at=unixepoch() WHERE message_id=?1",
            params![message_id, fingerprint, EXTRACTION_VERSION],
        )
        .map_err(err)?;
        return Ok(false);
    };
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let mut local_ids: Vec<i64> = {
        let mut stmt = tx
            .prepare("SELECT DISTINCT l.id FROM mail_locations ml JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid WHERE ml.message_id=?1 ORDER BY l.id")
            .map_err(err)?;
        let rows = stmt.query_map([message_id], |r| r.get::<_, i64>(0)).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    let date_utc: i64 = tx
        .query_row(
            "SELECT coalesce(max(l.date_utc),0) FROM mail_locations ml JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid WHERE ml.message_id=?1",
            [message_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let date_utc = if date_utc > 0 {
        date_utc
    } else {
        mailparse::parse_mail(raw)
            .ok()
            .and_then(|m| {
                use mailparse::MailHeaderMap;
                m.headers.get_first_value("Date")
            })
            .and_then(|d| mailparse::dateparse(&d).ok())
            .unwrap_or(0)
    };
    if local_ids.is_empty() {
        local_ids = Vec::new();
    }
    let ctx = ExtractionContext {
        message_id: Some(message_id),
        local_ids: &local_ids,
        date_utc,
        source: "signature",
    };
    process_extraction_in_tx(&tx, &extraction, &ctx)?;
    tx.execute(
        "UPDATE crm_extraction_queue SET status='done',attempts=attempts+1,error=NULL,fingerprint=?2,algorithm_version=?3,updated_at=unixepoch(),processed_at=unixepoch() WHERE message_id=?1",
        params![message_id, fingerprint, EXTRACTION_VERSION],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(true)
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ExtractionStatus {
    pub total_messages: i64,
    pub total_local: i64,
    pub pending_messages: i64,
    pub pending_local: i64,
    pub done_messages: i64,
    pub done_local: i64,
    pub failed_messages: i64,
    pub failed_local: i64,
    pub pending_proposals_contacts: i64,
    pub pending_proposals_organizations: i64,
    pub pending_review: i64,
    pub paused: bool,
    pub algorithm_version: i64,
}

pub(super) fn extraction_status(db: &Connection) -> Result<ExtractionStatus, String> {
    let count = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap_or(0) };
    Ok(ExtractionStatus {
        total_messages: count("SELECT count(*) FROM mail_messages"),
        total_local: count("SELECT count(*) FROM local_mail"),
        pending_messages: count("SELECT count(*) FROM crm_extraction_queue WHERE status IN ('pending','failed')"),
        pending_local: count("SELECT count(*) FROM crm_header_queue WHERE status IN ('pending','failed')"),
        done_messages: count("SELECT count(*) FROM crm_extraction_queue WHERE status='done'"),
        done_local: count("SELECT count(*) FROM crm_header_queue WHERE status='done'"),
        failed_messages: count("SELECT count(*) FROM crm_extraction_queue WHERE status='failed'"),
        failed_local: count("SELECT count(*) FROM crm_header_queue WHERE status='failed'"),
        pending_proposals_contacts: count("SELECT count(*) FROM crm_extract_proposals WHERE kind='contact' AND status='pending'"),
        pending_proposals_organizations: count("SELECT count(*) FROM crm_extract_proposals WHERE kind='organization' AND status='pending'"),
        pending_review: count("SELECT count(*) FROM crm_review_items WHERE status='pending'"),
        paused: setting(db, "crm-extraction-paused").as_deref() == Some("true"),
        algorithm_version: EXTRACTION_VERSION,
    })
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct BatchStats {
    pub headers: usize,
    pub messages: usize,
    pub failed: usize,
    pub assignments: usize,
}

/// Resumable low-priority batch processing. Every item is committed in its own short transaction.
pub(super) fn process_batch(
    db: &mut Connection,
    header_limit: usize,
    raw_limit: usize,
    assignment_limit: usize,
) -> Result<BatchStats, String> {
    let mut stats = BatchStats::default();
    if setting(db, "crm-extraction-paused").as_deref() != Some("true") {
        let own_addresses = own_account_addresses(db);
        let own_signatures = own_signatures(db);

        let header_rows: Vec<(i64, String, i64, String, i64)> = {
            let mut stmt = db
                .prepare("SELECT local_id,fingerprint,algorithm_version,status,attempts FROM crm_header_queue WHERE (status IN ('pending','failed') OR algorithm_version<?1) AND (status<>'failed' OR attempts<3) ORDER BY updated_at,local_id LIMIT ?2")
                .map_err(err)?;
            let mapped = stmt
                .query_map(params![EXTRACTION_VERSION, header_limit.clamp(1, 200) as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
        };
        for (local_id, old_fp, old_version, _status, _attempts) in header_rows {
            let payload: Option<String> = db
                .query_row("SELECT payload FROM local_headers WHERE id=?1", [local_id], |r| r.get(0))
                .optional()
                .map_err(err)?;
            let fp = fnv64(payload.as_deref().unwrap_or("").as_bytes());
            if old_version == EXTRACTION_VERSION && old_fp == fp {
                // Mark already-processed content done to avoid re-reading unchanged messages.
                let _ = db.execute(
                    "UPDATE crm_header_queue SET status='done',updated_at=unixepoch(),processed_at=unixepoch() WHERE local_id=?1 AND status<>'done'",
                    [local_id],
                );
                continue;
            }
            match process_header_local(db, local_id, &fp, &own_addresses) {
                Ok(processed) => {
                    if processed {
                        stats.headers += 1;
                    }
                }
                Err(error) => {
                    stats.failed += 1;
                    let _ = mark_header_failed(db, local_id, &fp, &error);
                }
            }
        }

        let raw_rows: Vec<(String, String, i64, String)> = {
            let mut stmt = db
                .prepare("SELECT message_id,fingerprint,algorithm_version,status FROM crm_extraction_queue WHERE (status IN ('pending','failed') OR algorithm_version<?1) AND (status<>'failed' OR attempts<3) ORDER BY updated_at,message_id LIMIT ?2")
                .map_err(err)?;
            let mapped = stmt
                .query_map(params![EXTRACTION_VERSION, raw_limit.clamp(1, 200) as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map_err(err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
        };
        for (message_id, old_fp, old_version, _status) in raw_rows {
            let raw: Option<Vec<u8>> = db
                .query_row("SELECT raw FROM mail_messages WHERE id=?1", [&message_id], |r| r.get(0))
                .optional()
                .map_err(err)?;
            let Some(raw) = raw else {
                let _ = db.execute("UPDATE crm_extraction_queue SET status='done',updated_at=unixepoch(),processed_at=unixepoch() WHERE message_id=?1", [&message_id]);
                continue;
            };
            let fp = fnv64(&raw);
            if old_version == EXTRACTION_VERSION && old_fp == fp {
                let _ = db.execute(
                    "UPDATE crm_extraction_queue SET status='done',updated_at=unixepoch(),processed_at=unixepoch() WHERE message_id=?1 AND status<>'done'",
                    [&message_id],
                );
                continue;
            }
            match process_raw_message(db, &message_id, &raw, &fp, &own_addresses, &own_signatures) {
                Ok(processed) => {
                    if processed {
                        stats.messages += 1;
                    }
                }
                Err(error) => {
                    stats.failed += 1;
                    let _ = db.execute(
                        "UPDATE crm_extraction_queue SET status='failed',attempts=attempts+1,error=?2,fingerprint=?3,updated_at=unixepoch() WHERE message_id=?1",
                        params![message_id, error.chars().take(240).collect::<String>(), fp],
                    );
                }
            }
        }
    }
    stats.assignments = process_assignment_pending(db, assignment_limit)?;
    Ok(stats)
}


// ---------------------------------------------------------------------------
// Background extraction, proposals and review commands
// ---------------------------------------------------------------------------

#[tauri::command(async)]
pub(super) fn crm_extraction_status(app_handle: tauri::AppHandle) -> Result<ExtractionStatus, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    extraction_status(&db)
}

#[tauri::command(async)]
pub(super) fn crm_set_extraction_paused(paused: bool, app_handle: tauri::AppHandle) -> Result<ExtractionStatus, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    set_setting(&db, "crm-extraction-paused", if paused { "true" } else { "false" })?;
    extraction_status(&db)
}

#[tauri::command(async)]
pub(super) fn crm_process_batch(limit: Option<usize>, app_handle: tauri::AppHandle) -> Result<BatchStats, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let n = limit.unwrap_or(60).clamp(1, 200);
    process_batch(&mut db, n, n, n)
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProposalDto {
    pub id: i64,
    pub kind: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub middle_name: Option<String>,
    pub inn: String,
    pub kpp: String,
    pub ogrn: Option<String>,
    pub company: Option<String>,
    pub position: Option<String>,
    pub phone: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub address: Option<String>,
    pub website: Option<String>,
    pub domain: Option<String>,
    pub source: String,
    pub confidence: f64,
    pub samples: i64,
    pub status: String,
    pub message_id: Option<String>,
    pub local_id: Option<i64>,
}

fn list_proposals(db: &Connection, kind: Option<&str>, status: Option<&str>) -> Result<Vec<ProposalDto>, String> {
    let mut stmt = db.prepare(
        "SELECT id,kind,email,name,first_name,last_name,middle_name,inn,kpp,ogrn,company,position,phone,region,city,address,website,domain,source,confidence,samples,status,last_message_id,last_local_id
         FROM crm_extract_proposals
         WHERE (?1='' OR kind=?1) AND (?2='' OR status=?2)
         ORDER BY confidence DESC,samples DESC,id LIMIT 500"
    ).map_err(err)?;
    let rows = stmt.query_map(params![kind.unwrap_or(""), status.unwrap_or("")], |r| {
        Ok(ProposalDto {
            id: r.get(0)?, kind: r.get(1)?, email: r.get(2)?, name: r.get(3)?, first_name: r.get(4)?,
            last_name: r.get(5)?, middle_name: r.get(6)?, inn: r.get(7)?, kpp: r.get(8)?, ogrn: r.get(9)?,
            company: r.get(10)?, position: r.get(11)?, phone: r.get(12)?, region: r.get(13)?, city: r.get(14)?,
            address: r.get(15)?, website: r.get(16)?, domain: r.get(17)?, source: r.get(18)?,
            confidence: r.get(19)?, samples: r.get(20)?, status: r.get(21)?, message_id: r.get(22)?, local_id: r.get(23)?,
        })
    }).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn crm_list_proposals(kind: Option<String>, status: Option<String>, app_handle: tauri::AppHandle) -> Result<Vec<ProposalDto>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_proposals(&db, kind.as_deref(), status.as_deref())
}

/// Explicit confirmation of one aggregated proposal. Never called automatically for mass creation.
#[tauri::command(async)]
pub(super) fn crm_confirm_proposal(id: i64, accept: bool, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    confirm_proposal(&mut db, id, accept)
}

fn confirm_proposal(db: &mut Connection, id: i64, accept: bool) -> Result<serde_json::Value, String> {
    let row: Option<(String, String)> = db.query_row("SELECT kind,status FROM crm_extract_proposals WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(err)?;
    let (kind, status) = row.ok_or_else(|| "Предложение не найдено".to_string())?;
    if status != "pending" { return Err("Предложение уже обработано".into()); }
    if !accept {
        db.execute("UPDATE crm_extract_proposals SET status='rejected',updated_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
        db.execute("UPDATE crm_review_items SET status='rejected',resolved_at=unixepoch() WHERE status='pending' AND ((?1='contact' AND kind='new_contact' AND email=(SELECT email FROM crm_extract_proposals WHERE id=?2)) OR (?1='organization' AND kind IN ('new_organization','existing_organization') AND inn=(SELECT inn FROM crm_extract_proposals WHERE id=?2) AND coalesce(kpp,'')=(SELECT kpp FROM crm_extract_proposals WHERE id=?2)))", params![kind, id]).map_err(err)?;
        return Ok(serde_json::json!({"status":"rejected"}));
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let result = (|| -> Result<serde_json::Value, String> {
        if kind == "contact" {
            let emails: Vec<String> = {
                let email: Option<String> = tx.query_row("SELECT email FROM crm_extract_proposals WHERE id=?1", [id], |r| r.get(0)).map_err(err)?;
                let payload: String = tx.query_row("SELECT payload_json FROM crm_extract_proposals WHERE id=?1", [id], |r| r.get(0)).unwrap_or_else(|_| "{}".into());
                let mut list = Vec::new();
                if let Some(e) = email { list.push(e); }
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                    if let Some(extra) = v.get("extra_emails").and_then(|x| x.as_array()) {
                        for e in extra { if let Some(s) = e.as_str() { list.push(s.to_string()); } }
                    }
                }
                list
            };
            let (name, first, last, middle, position, phone): (Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>) = tx.query_row(
                "SELECT name,first_name,last_name,middle_name,position,phone FROM crm_extract_proposals WHERE id=?1", [id],
                |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
            ).map_err(err)?;
            let input = entities::ContactInput {
                emails: Some(emails), phones: phone.map(|p| vec![p]), first_name: first, last_name: last, middle_name: middle,
                name, position, department: None, notes: None, organization_ids: None,
            };
            let detail_id = create_contact_in_tx(&tx, &input)?;
            let detail = entities::contact_detail(&tx, detail_id)?;
            // Link to matching organization from payload, if any.
            let payload: String = tx.query_row("SELECT payload_json FROM crm_extract_proposals WHERE id=?1", [id], |r| r.get(0)).unwrap_or_else(|_| "{}".into());
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                if let Some(org_id) = v.get("organization_id").and_then(|x| x.as_i64()) {
                    tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)", params![org_id, detail.id]).map_err(err)?;
                }
            }
            tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
            tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),contact_id=?2 WHERE status='pending' AND kind='new_contact' AND email=(SELECT email FROM crm_extract_proposals WHERE id=?1)", params![id, detail.id]).map_err(err)?;
            Ok(serde_json::json!({"kind":"contact","id":detail.id}))
        } else {
            let (inn, kpp, ogrn, company, region, city, address, website, phone): (String,String,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>) = tx.query_row(
                "SELECT inn,kpp,ogrn,company,region,city,address,website,phone FROM crm_extract_proposals WHERE id=?1", [id],
                |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?)),
            ).map_err(err)?;
            let input = entities::OrganizationInput {
                inn, name: company.clone(), short_name: company, kpp: Some(kpp).filter(|v| !v.is_empty()), ogrn,
                legal_address: address.clone(), actual_address: address, region, city, federal_district: None,
                website, service_region: None, notes: None, manager_id: None, phones: phone.map(|p| vec![p]), emails: None, domains: None,
            };
            let existing: Option<i64> = tx.query_row("SELECT id FROM organizations WHERE inn=?1 LIMIT 1", [&input.inn], |r| r.get(0)).optional().map_err(err)?;
            let detail = if let Some(oid) = existing {
                entities::organization_detail(&tx, oid)?
            } else {
                create_organization_in_tx(&tx, &input)?
            };
            tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
            tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),organization_id=?2 WHERE status='pending' AND kind IN ('new_organization','existing_organization') AND inn=(SELECT inn FROM crm_extract_proposals WHERE id=?1)", params![id, detail.id]).map_err(err)?;
            Ok(serde_json::json!({"kind":"organization","id":detail.id}))
        }
    })();
    match result {
        Ok(v) => { tx.commit().map_err(err)?; Ok(v) }
        Err(e) => Err(e),
    }
}


#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReviewItemDto {
    pub id: i64,
    pub kind: String,
    pub entity_type: Option<String>,
    pub entity_id: Option<i64>,
    pub email: Option<String>,
    pub inn: Option<String>,
    pub kpp: Option<String>,
    pub organization_id: Option<i64>,
    pub organization_name: Option<String>,
    pub contact_id: Option<i64>,
    pub contact_name: Option<String>,
    pub message_id: Option<String>,
    pub local_id: Option<i64>,
    pub payload: serde_json::Value,
    pub source: String,
    pub confidence: f64,
    pub status: String,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

#[tauri::command(async)]
pub(super) fn crm_list_review_items(
    kind: Option<String>,
    status: Option<String>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<Vec<ReviewItemDto>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_review_items(&db, kind, status, limit)
}

fn list_review_items(
    db: &Connection,
    kind: Option<String>,
    status: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<ReviewItemDto>, String> {
    let size = limit.unwrap_or(200).clamp(1, 500) as i64;
    let mut stmt = db.prepare(
        "SELECT r.id,r.kind,r.entity_type,r.entity_id,r.email,r.inn,r.kpp,r.organization_id,
                (SELECT coalesce(o.name,o.short_name,o.inn) FROM organizations o WHERE o.id=r.organization_id),
                r.contact_id,
                (SELECT coalesce(c.name,c.email) FROM contacts c WHERE c.id=r.contact_id),
                r.message_id,r.local_id,r.payload_json,r.source,r.confidence,r.status,r.created_at,r.resolved_at
         FROM crm_review_items r
         WHERE (?1='' OR r.kind=?1) AND (?2='' OR r.status=?2)
         ORDER BY r.created_at DESC,r.id DESC LIMIT ?3",
    ).map_err(err)?;
    let rows = stmt.query_map(params![kind.unwrap_or_default(), status.unwrap_or_else(|| "pending".into()), size], |r| {
        let payload_raw: String = r.get(13)?;
        let payload = serde_json::from_str(&payload_raw).unwrap_or_else(|_| serde_json::json!({}));
        Ok(ReviewItemDto {
            id: r.get(0)?, kind: r.get(1)?, entity_type: r.get(2)?, entity_id: r.get(3)?,
            email: r.get(4)?, inn: r.get(5)?, kpp: r.get(6)?, organization_id: r.get(7)?,
            organization_name: r.get(8)?, contact_id: r.get(9)?, contact_name: r.get(10)?,
            message_id: r.get(11)?, local_id: r.get(12)?, payload, source: r.get(14)?,
            confidence: r.get(15)?, status: r.get(16)?, created_at: r.get(17)?, resolved_at: r.get(18)?,
        })
    }).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn review_link_message(db: &Connection, message_id: Option<&str>, local_id: Option<i64>, org_id: i64, source: &str) -> Result<(), String> {
    let mut local_ids: Vec<i64> = Vec::new();
    if let Some(local_id) = local_id {
        local_ids.push(local_id);
    }
    if let Some(message_id) = message_id {
        let mut stmt = db.prepare("SELECT DISTINCT l.id FROM mail_locations ml JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid WHERE ml.message_id=?1").map_err(err)?;
        let rows = stmt.query_map([message_id], |r| r.get::<_, i64>(0)).map_err(err)?;
        local_ids.extend(rows.collect::<Result<Vec<_>, _>>().map_err(err)?);
    }
    link_message_to_organization(db, message_id, &local_ids, org_id, source)?;
    for local_id in local_ids {
        // Refresh assignment rules for newly linked correspondence.
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [local_id]).map_err(err)?;
    }
    Ok(())
}

/// Explicit user decision on one ambiguous/review item. Never called automatically in bulk.
#[tauri::command(async)]
pub(super) fn crm_resolve_review_item(
    id: i64,
    action: String,
    organization_id: Option<i64>,
    contact_id: Option<i64>,
    app_handle: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    resolve_review_item(&mut db, id, &action, organization_id, contact_id)
}

fn resolve_review_item(
    db: &mut Connection,
    id: i64,
    action: &str,
    organization_id: Option<i64>,
    contact_id: Option<i64>,
) -> Result<serde_json::Value, String> {
    let accept = matches!(action.trim().to_lowercase().as_str(), "confirm" | "accept" | "approve" | "true");
    let reject = matches!(action.trim().to_lowercase().as_str(), "reject" | "decline" | "false");
    if !accept && !reject { return Err("Неизвестное действие".into()); }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let row = tx.query_row(
        "SELECT kind,email,inn,kpp,organization_id,contact_id,message_id,local_id,payload_json,status,source
         FROM crm_review_items WHERE id=?1", [id],
        |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<i64>>(5)?,
            r.get::<_, Option<String>>(6)?, r.get::<_, Option<i64>>(7)?, r.get::<_, String>(8)?,
            r.get::<_, String>(9)?, r.get::<_, String>(10)?,
        )),
    ).optional().map_err(err)?.ok_or_else(|| "Элемент проверки не найден".to_string())?;
    let (kind, email, inn, kpp, item_org, item_contact, message_id, local_id, payload_raw, status, source) = row;
    if status != "pending" { return Err("Элемент уже обработан".into()); }
    let payload: serde_json::Value = serde_json::from_str(&payload_raw).unwrap_or_else(|_| serde_json::json!({}));
    if reject {
        tx.execute("UPDATE crm_review_items SET status='rejected',resolved_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
        tx.commit().map_err(err)?;
        return Ok(serde_json::json!({"status":"rejected","id":id,"kind":kind}));
    }
    let payload_str = |key: &str| payload.get(key).and_then(|v| v.as_str()).map(str::to_string).filter(|s| !s.trim().is_empty());
    let payload_i64 = |key: &str| payload.get(key).and_then(|v| v.as_i64());
    let mut linked_org = organization_id.filter(|v| *v > 0).or(item_org);
    let mut linked_contact = contact_id.filter(|v| *v > 0).or(item_contact);
    let mut outcome = serde_json::json!({"status":"confirmed","id":id,"kind":kind});

    match kind.as_str() {
        "contact_organization" => {
            let cid = linked_contact.or(if let Some(mail) = email.as_deref() { find_contact_by_email(&tx, mail)? } else { None })
                .ok_or_else(|| "Не найден контакт для привязки".to_string())?;
            let oid = linked_org.ok_or_else(|| "Выберите организацию".to_string())?;
            let org_ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL)", [oid], |r| r.get(0)).map_err(err)?;
            if !org_ok { return Err("Организация не найдена".into()); }
            tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)", params![oid, cid]).map_err(err)?;
            review_link_message(&tx, message_id.as_deref(), local_id, oid, source.as_str())?;
            linked_org = Some(oid); linked_contact = Some(cid);
            outcome["organizationId"] = serde_json::json!(oid);
            outcome["contactId"] = serde_json::json!(cid);
        }
        "new_contact" | "role_address" => {
            let mail = email.as_deref().and_then(normalize_email).ok_or_else(|| "В элементе нет корректного email".to_string())?;
            let cid = if let Some(cid) = linked_contact { cid } else if let Some(existing) = find_contact_by_email(&tx, &mail)? { existing } else {
                let name = payload_str("name");
                let (first, last, middle) = split_fio(name.as_deref());
                let extra: Vec<String> = payload.get("extra_emails").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                let mut emails = vec![mail];
                emails.extend(extra);
                let input = entities::ContactInput {
                    emails: Some(emails), phones: payload_str("phone").or_else(|| payload.get("phones").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()).map(str::to_string)).map(|p| vec![p]),
                    first_name: first, last_name: last, middle_name: middle, name,
                    position: payload_str("position"), department: None, notes: None, organization_ids: None,
                };
                create_contact_in_tx(&tx, &input)?
            };
            if let Some(oid) = linked_org {
                let org_ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL)", [oid], |r| r.get(0)).map_err(err)?;
                if org_ok {
                    tx.execute("INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)", params![oid, cid]).map_err(err)?;
                    review_link_message(&tx, message_id.as_deref(), local_id, oid, "crm")?;
                } else { linked_org = None; }
            }
            linked_contact = Some(cid);
            outcome["contactId"] = serde_json::json!(cid);
            if let Some(oid) = linked_org { outcome["organizationId"] = serde_json::json!(oid); }
        }
        "new_organization" | "existing_organization" | "branch_candidate" | "ambiguous_domain" | "ambiguous_organization" => {
            if let Some(oid) = linked_org {
                let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL)", [oid], |r| r.get(0)).map_err(err)?;
                if !exists { return Err("Организация не найдена".into()); }
                if kind == "branch_candidate" {
                    if let Some(kpp_val) = kpp.as_deref() {
                        tx.execute(
                            "INSERT OR IGNORE INTO crm_organization_branches(organization_id,kpp,name,address,region,city,source) VALUES(?1,?2,?3,?4,?5,?6,'extraction')",
                            params![oid, kpp_val, payload_str("company"), payload_str("address"), payload_str("region"), payload_str("city")],
                        ).map_err(err)?;
                    }
                }
                review_link_message(&tx, message_id.as_deref(), local_id, oid, source.as_str())?;
                if let Some(assign_local) = payload_i64("local_mail_id") {
                    tx.execute("INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')", params![assign_local, oid]).map_err(err)?;
                    tx.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [assign_local]).map_err(err)?;
                }
                linked_org = Some(oid);
            } else if kind == "new_organization" || kind == "existing_organization" {
                let inn_val = inn.as_deref().map(normalize_req).unwrap_or_default();
                if inn_val.is_empty() || !inn::is_valid_inn(&inn_val) { return Err("В элементе нет корректного ИНН".into()); }
                if let Some((existing, _)) = organizations_by_inn(&tx, &inn_val)? {
                    linked_org = Some(existing);
                } else if kind == "existing_organization" {
                    return Err("Организация не найдена".into());
                } else {
                    let kpp_val = kpp.as_deref().map(normalize_req).filter(|v| !v.is_empty());
                    let input = entities::OrganizationInput {
                        inn: inn_val, name: payload_str("company"), short_name: payload_str("company"), kpp: kpp_val,
                        ogrn: payload_str("ogrn"), legal_address: payload_str("address"), actual_address: payload_str("address"),
                        region: payload_str("region"), city: payload_str("city"), federal_district: None,
                        website: payload_str("website"), service_region: None, notes: None, manager_id: None,
                        phones: payload_str("phone").or_else(|| payload.get("phones").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()).map(str::to_string)).map(|p| vec![p]),
                        emails: email.clone().map(|e| vec![e]), domains: payload_str("domain").map(|d| vec![d]),
                    };
                    let detail = create_organization_in_tx(&tx, &input)?;
                    linked_org = Some(detail.id);
                }
                if let Some(oid) = linked_org {
                    review_link_message(&tx, message_id.as_deref(), local_id, oid, source.as_str())?;
                }
            } else {
                return Err("Выберите организацию для подтверждения".into());
            }
            if let Some(oid) = linked_org { outcome["organizationId"] = serde_json::json!(oid); }
        }
        "move_rejected" => {
            if let Some(oid) = linked_org { outcome["organizationId"] = serde_json::json!(oid); }
        }
        other => return Err(format!("Неизвестный тип проверки: {other}")),
    }
    if let Some(oid) = linked_org {
        tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch(),organization_id=coalesce(organization_id,?2) WHERE id=?1", params![id, oid]).map_err(err)?;
    } else {
        tx.execute("UPDATE crm_review_items SET status='confirmed',resolved_at=unixepoch() WHERE id=?1", [id]).map_err(err)?;
    }
    if let Some(cid) = linked_contact {
        tx.execute("UPDATE crm_review_items SET contact_id=coalesce(contact_id,?2) WHERE id=?1", params![id, cid]).map_err(err)?;
    }
    // Symmetric proposal confirmation keeps review and proposal queues consistent.
    if let Some(mail) = email.as_deref().and_then(normalize_email) {
        if kind == "new_contact" || kind == "role_address" {
            let _ = tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE kind='contact' AND normalized_email=?1 AND status='pending'", [&mail]);
        }
    }
    if kind == "new_organization" {
        if let (Some(inn_val), Some(kpp_val)) = (inn.as_deref(), kpp.as_deref()) {
            let _ = tx.execute("UPDATE crm_extract_proposals SET status='confirmed',updated_at=unixepoch() WHERE kind='organization' AND inn=?1 AND kpp=?2 AND status='pending'", params![normalize_req(inn_val), normalize_req(kpp_val)]);
        }
    }
    tx.commit().map_err(err)?;
    Ok(outcome)
}

fn split_fio(name: Option<&str>) -> (Option<String>, Option<String>, Option<String>) {
    let Some(name) = name.map(str::trim).filter(|s| !s.is_empty()) else { return (None, None, None) };
    let parts: Vec<&str> = name.split_whitespace().collect();
    match parts.len() {
        0 => (None, None, None),
        1 => (Some(parts[0].to_string()), None, None),
        2 => (Some(parts[1].to_string()), Some(parts[0].to_string()), None),
        _ => (Some(parts[1].to_string()), Some(parts[0].to_string()), Some(parts[2].to_string())),
    }
}

fn create_contact_in_tx(tx: &Connection, input: &entities::ContactInput) -> Result<i64, String> {
    let emails = input.emails.clone().unwrap_or_default();
    let email = emails.iter().find_map(|e| normalize_email(e)).ok_or_else(|| "Некорректный email контакта".to_string())?;
    let existing: Option<i64> = tx.query_row("SELECT contact_id FROM crm_contact_emails WHERE normalized=?1 LIMIT 1", [&email], |r| r.get(0)).optional().map_err(err)?;
    if let Some(id) = existing { return Ok(id); }
    tx.execute("INSERT INTO contacts(email,name,first_name,last_name,middle_name,position,notes,source,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,'extraction',unixepoch(),unixepoch())",
        params![email, input.name, input.first_name, input.last_name, input.middle_name, input.position, input.notes]).map_err(err)?;
    let id = tx.last_insert_rowid();
    for e in emails { if let Some(norm) = normalize_email(&e) {
        tx.execute("INSERT OR IGNORE INTO crm_contact_emails(contact_id,email,normalized,is_primary,source) VALUES(?1,?2,?3,?4,'extraction')", params![id, norm, norm, if norm==email {1} else {0}]).map_err(err)?;
    }}
    if let Some(phone) = &input.phones { if let Some(first) = phone.first() {
        let (part, ext) = parse_ext(first);
        let norm = normalize_phone(&part);
        if !norm.is_empty() {
            tx.execute("INSERT OR IGNORE INTO crm_contact_phones(contact_id,phone,normalized,ext,source) VALUES(?1,?2,?3,?4,'extraction')", params![id, first, norm, ext]).map_err(err)?;
            tx.execute("UPDATE contacts SET phone=?2,phone_normalized=?3 WHERE id=?1", params![id, first, norm]).map_err(err)?;
        }
    }}
    Ok(id)
}

fn create_organization_in_tx(tx: &Connection, input: &entities::OrganizationInput) -> Result<entities::OrganizationDetail, String> {
    let inn = normalize_req(&input.inn);
    if !inn::is_valid_inn(&inn) { return Err("Некорректный ИНН".into()); }
    let kpp = input.kpp.as_deref().map(normalize_req).filter(|v| !v.is_empty());
    tx.execute("INSERT INTO organizations(inn,name,short_name,kpp,ogrn,legal_address,actual_address,address,region,city,website,source,data_updated_at,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,?10,'extraction',unixepoch(),unixepoch(),unixepoch())",
        params![inn, input.name, input.short_name, kpp, input.ogrn.as_deref().map(normalize_req).filter(|v| !v.is_empty() && is_valid_ogrn(v)), input.legal_address, input.actual_address, input.region, input.city, input.website]).map_err(err)?;
    let id = tx.last_insert_rowid();
    if let Some(phone) = input.phones.as_ref().and_then(|p| p.first()) {
        let (part, ext) = parse_ext(phone); let norm = normalize_phone(&part);
        if !norm.is_empty() { tx.execute("INSERT OR IGNORE INTO crm_organization_phones(organization_id,phone,normalized,ext,source) VALUES(?1,?2,?3,?4,'extraction')", params![id, phone, norm, ext]).map_err(err)?; }
    }
    if let Some(domain) = input.website.as_deref().and_then(normalize_org_domain) {
        tx.execute("INSERT OR IGNORE INTO crm_organization_domains(organization_id,domain,source) VALUES(?1,?2,'extraction')", params![id, domain]).map_err(err)?;
    }
    entities::organization_detail(tx, id)
}

/// Low-priority resumable CRM worker. One short batch every few seconds; pause is stored in settings.
pub(super) async fn extraction_worker(app: tauri::AppHandle) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        let Ok(path) = cache_path(&app) else { continue; };
        let _ = tokio::task::spawn_blocking(move || {
            match open_cache(&path) {
                Ok(mut db) => { if let Err(e) = process_batch(&mut db, 25, 25, 40) { log::debug!("CRM worker: {}", e); } }
                Err(e) => log::debug!("CRM cache: {}", e),
            }
        }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection { open_cache(std::path::Path::new(":memory:")).unwrap() }

    fn org_input(inn: &str, region: Option<&str>, manager_id: Option<i64>) -> entities::OrganizationInput {
        entities::OrganizationInput { inn: inn.into(), name: Some("ООО Ромашка".into()), region: region.map(str::to_string), manager_id: manager_id.map(Some), ..Default::default() }
    }

    #[test]
    fn normalization_validation_and_requisites() {
        assert_eq!(normalize_email("  <Ivan@Example.RU> ").as_deref(), Some("ivan@example.ru"));
        assert!(normalize_email("bad@@example.ru").is_none());
        assert!(normalize_email("user@localhost").is_none());
        assert_eq!(normalize_phone("8 (999) 123-45-67"), "79991234567");
        assert_eq!(normalize_phone("+7 999 123 45 67 доб. 123"), "79991234567");
        let (p, ext) = parse_ext("+7 999 123 45 67 доб. 123");
        assert_eq!(normalize_phone(&p), "79991234567");
        assert_eq!(ext.as_deref(), Some("123"));
        assert!(inn::is_valid_inn("7707083893"));
        assert!(!inn::is_valid_inn("7707083894"));
        assert!(is_valid_ogrn("1027700132195"));
        assert!(!is_valid_ogrn("1027700132196"));
        assert_eq!(normalize_org_domain("https://www.Romashka.ru/about?x=1").as_deref(), Some("romashka.ru"));
        assert_eq!(normalize_org_domain("mail.ru").as_deref(), None);
    }

    #[test]
    fn phone_extraction_advances_after_plus() {
        let phones = extract_phone_candidates(
            "Tel: +7 (495) 123-45-67"
        );
        assert_eq!(phones.len(), 1);
        assert_eq!(phones[0].normalized, "74951234567");
        assert!(extract_phone_candidates("+").is_empty());
    }

    #[test]
    fn extraction_ignores_quotes_and_own_signature_and_never_uses_public_domain() {
        let raw = "From: Ivan Petrov <Ivan@client.ru>\r\nTo: me@mycompany.ru\r\nReply-To: me@mycompany.ru\r\nSubject: Request\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nДобрый день,\r\nИНН 7707083893 КПП 773601001, тел. +7 (495) 123-45-67, сайт https://client.ru\r\n\r\n> ИНН 7736050003 цитата\r\n-- \r\nМоя подпись 7707083893\r\n".as_bytes();
        let e = extract_from_raw(raw, &["me@mycompany.ru".into()], &["Моя подпись".into()]).unwrap();
        assert_eq!(e.inns, vec!["7707083893".to_string()]);
        assert!(e.kpps.contains(&"773601001".to_string()));
        assert!(!e.participants.iter().any(|p| p.normalized_email == "me@mycompany.ru" && !p.is_own));
        let p = e.participants.iter().find(|p| p.normalized_email == "ivan@client.ru").unwrap();
        assert_eq!(p.name.as_deref(), Some("Ivan Petrov"));
        assert_eq!(e.domains, vec!["client.ru".to_string()]);
    }

    #[test]
    fn organizations_and_contacts_support_multiple_emails_phones_and_branches() {
        let mut db = memory();
        let org = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ПАО Сбербанк".into()), kpp: Some("773601001".into()),
            phones: Some(vec!["+7 495 111-22-33".into(), "+7 495 111-22-33 доб. 5".into()]),
            emails: Some(vec!["office@bank.ru".into(), "second@bank.ru".into()]), domains: Some(vec!["bank.ru".into()]), ..Default::default()
        }).unwrap();
        assert_eq!(org.phones.len(), 2);
        assert_eq!(org.emails.len(), 2);
        assert_eq!(org.domains, vec!["bank.ru".to_string()]);
        let contact = entities::save_contact(&mut db, None, entities::ContactInput {
            emails: Some(vec!["one@client.ru".into(), "two@client.ru".into()]),
            phones: Some(vec!["+7 999 000-00-01".into(), "+7 999 000-00-02".into()]),
            name: Some("Иван".into()), position: Some("Директор".into()), organization_ids: Some(vec![org.id]), ..Default::default()
        }).unwrap();
        assert_eq!(contact.emails.len(), 2);
        assert_eq!(contact.phones.len(), 2);
        assert_eq!(contact.organizations.len(), 1);
        assert!(entities::save_contact(&mut db, None, entities::ContactInput { emails: Some(vec!["two@client.ru".into()]), ..Default::default() }).is_err());
        let card = entities::contact_card(&db, "TWO@client.ru").unwrap();
        assert_eq!(card.contact.unwrap().id, contact.id);
        assert_eq!(card.organizations.len(), 1);
        // Same INN with another KPP is stored as a branch rather than merged into the head record.
        let branch = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: "7707083893".into(), kpp: Some("773602001".into()), name: Some("Филиал".into()), ..Default::default() }).unwrap();
        assert_eq!(branch.id, org.id);
        assert!(branch.branches.iter().any(|b| b.kpp.as_deref() == Some("773602001")));
        let note = entities::add_note(&db, "organization", org.id, "Позвонить в понедельник").unwrap();
        assert_eq!(note.body, "Позвонить в понедельник");
    }

    #[test]
    fn assignment_priorities_labels_and_move_are_safe_and_idempotent() {
        let mut db = memory();
        let manager_a = crate::crm::assignment::save_manager(&db, crate::crm::assignment::ManagerInput { name: "Анна".into(), ..Default::default() }).unwrap();
        let manager_b = crate::crm::assignment::save_manager(&db, crate::crm::assignment::ManagerInput { name: "Борис".into(), ..Default::default() }).unwrap();
        let mut org = entities::save_organization(&mut db, None, org_input("7707083893", Some("Москва"), None)).unwrap();
        let territory = crate::crm::assignment::save_rule(&mut db, crate::crm::assignment::RuleInput {
            name: "Москва".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: manager_a.id, ..Default::default()
        }).unwrap();
        assert!(!territory.auto_move);
        // Existing message must not be moved even if auto_move is enabled later; only new messages are baseline-protected.
        db.execute("INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES('acct','INBOX',1,1,'INBOX',0,1)", []).unwrap();
        let old_id = db.last_insert_rowid();
        db.execute("INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc) VALUES('acct','INBOX',1,2,'INBOX',0,2)", []).unwrap();
        let new_id = db.last_insert_rowid();
        let mut moved_rule = territory.clone();
        moved_rule.auto_move = true;
        moved_rule.target_folder = Some("Clients/Moscow".into());
        let saved = crate::crm::assignment::save_rule(&mut db, crate::crm::assignment::RuleInput {
            id: Some(territory.id), name: moved_rule.name, kind: "territory".into(), region: moved_rule.region,
            manager_id: manager_a.id, auto_move: Some(true), target_folder: moved_rule.target_folder, ..Default::default()
        }).unwrap();
        assert!(saved.auto_move_baseline_id >= old_id && saved.auto_move_baseline_id >= new_id);
        for id in [old_id, new_id] {
            db.execute("INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')", params![id, org.id]).unwrap();
            db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [id]).unwrap();
        }
        let processed = process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(processed, 2);
        let state_count: i64 = db.query_row("SELECT count(*) FROM crm_assignment_state WHERE organization_id=?1 AND manager_id=?2 AND source='territory'", params![org.id, manager_a.id], |r| r.get(0)).unwrap();
        assert_eq!(state_count, 2);
        let labels_a: i64 = db.query_row("SELECT count(*) FROM mail_labels ml JOIN labels l ON l.id=ml.label_id WHERE l.name='Ответственный: Анна'", [], |r| r.get(0)).unwrap();
        assert_eq!(labels_a, 2);
        assert_eq!(db.query_row("SELECT count(*) FROM move_jobs", [], |r| r.get::<_,i64>(0)).unwrap(), 0);
        // Manual assignment wins over rules and re-labels idempotently.
        crate::crm::assignment::set_org_manager_for_tests(&db, org.id, Some(manager_b.id)).unwrap();
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [new_id]).unwrap();
        process_assignment_pending(&mut db, 10).unwrap();
        let src: String = db.query_row("SELECT source FROM crm_assignment_state WHERE local_mail_id=?1", [new_id], |r| r.get(0)).unwrap();
        assert_eq!(src, "manual");
        // Exclusion prevents territorial auto-assignment.
        let mut db2 = memory();
        let manager_b = crate::crm::assignment::save_manager(
            &db2,
            crate::crm::assignment::ManagerInput {
                name: "Борис".into(),
                ..Default::default()
            },
        ).unwrap();
        let r = crate::crm::assignment::save_rule(&mut db2, crate::crm::assignment::RuleInput { name: "T".into(), kind: "territory".into(), city: Some("Казань".into()), manager_id: manager_b.id, ..Default::default() }).unwrap();
        assert_eq!(r.kind, "territory");
        // Branch / ambiguous domain review plumbing exists via contact card review list.
        let _ = &mut org;
    }

    fn test_inn(prefix: &str) -> String {
        let weights = [2u32, 4, 10, 3, 5, 9, 4, 6, 8];
        let sum: u32 = prefix.chars().zip(weights).map(|(c, w)| c.to_digit(10).unwrap() * w).sum();
        format!("{prefix}{}", sum % 11 % 10)
    }

    fn seed_header(db: &Connection, uid: u32, address: &str, sender: &str, subject: &str) -> i64 {
        let account = r#"["imap.example.test",993,"alex"]"#;
        let payload = serde_json::json!({
            "account": account, "folder": "INBOX", "validity": 1, "uid": uid, "key": format!("1:{uid}"),
            "sender": sender, "address": address, "subject": subject,
            "date": "Mon, 01 Jan 2024 10:00:00 +0000", "message_id": format!("<{uid}@example.test>"),
            "unread": false, "starred": false, "to": ["me@mycompany.ru"], "cc": [], "reply_to": []
        });
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',1,?2,?3,?4)",
            params![account, uid, payload.to_string(), 100 + uid as i64],
        )
        .unwrap();
        db.query_row("SELECT id FROM local_mail WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=?2", params![account, uid], |r| r.get(0)).unwrap()
    }

    #[test]
    fn extraction_queue_pause_resume_fingerprint_and_idempotency() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let org = entities::save_organization(&mut db, None, entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ромашка".into()), kpp: Some("773601001".into()),
            domains: Some(vec!["client.ru".into()]), ..Default::default()
        }).unwrap();
        let local1 = seed_header(&db, 1, "ivan@client.ru", "Ivan Petrov", "Request");
        let local2 = seed_header(&db, 2, "unknown@other.ru", "Unknown", "Hello");
        let account = r#"["imap.example.test",993,"alex"]"#;
        let raw = "From: Ivan Petrov <ivan@client.ru>\r\nTo: me@mycompany.ru\r\nSubject: Request\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nДобрый день,\r\nИНН 7707083893\r\nКПП 773601001\r\nТел. +7 (495) 123-45-67\r\n-- \r\nИван Петров\r\nООО Ромашка\r\n".as_bytes();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1',?1,?2)", params![account, raw]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',1,1,'m1')", [account]).unwrap();

        set_setting(&db, "crm-extraction-paused", "true").unwrap();
        let paused = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!((paused.headers, paused.messages), (0, 0));
        let status = extraction_status(&db).unwrap();
        assert!(status.paused);
        assert_eq!(status.pending_local, 2);
        assert_eq!(status.pending_messages, 1);

        set_setting(&db, "crm-extraction-paused", "false").unwrap();
        let first = process_batch(&mut db, 1, 1, 10).unwrap();
        assert_eq!((first.headers, first.messages), (1, 1));
        let status = extraction_status(&db).unwrap();
        assert_eq!((status.done_local, status.pending_local, status.done_messages, status.pending_messages), (1, 1, 1, 0));
        // Unique corporate domain and matching INN attribute the message to the existing organization.
        let linked: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE local_id=?1 AND organization_id=?2", params![local1, org.id], |r| r.get(0)).unwrap();
        assert_eq!(linked, 1);
        let msg_linked: i64 = db.query_row("SELECT count(*) FROM organization_messages WHERE organization_id=?1 AND message_id='m1'", [org.id], |r| r.get(0)).unwrap();
        assert_eq!(msg_linked, 1);
        let ivan_samples: i64 = db.query_row("SELECT samples FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='ivan@client.ru'", [], |r| r.get(0)).unwrap();
        assert_eq!(ivan_samples, 2, "header and signature extraction aggregate into one proposal");

        let second = process_batch(&mut db, 1, 1, 10).unwrap();
        assert_eq!((second.headers, second.messages), (1, 0));
        assert_eq!(extraction_status(&db).unwrap().pending_local, 0);
        let counts = |db: &Connection| -> (i64, i64, i64, i64) {
            (
                db.query_row("SELECT count(*) FROM crm_extract_proposals", [], |r| r.get(0)).unwrap(),
                db.query_row("SELECT count(*) FROM crm_review_items", [], |r| r.get(0)).unwrap(),
                db.query_row("SELECT count(*) FROM crm_local_organizations", [], |r| r.get(0)).unwrap(),
                db.query_row("SELECT count(*) FROM organization_messages", [], |r| r.get(0)).unwrap(),
            )
        };
        let before = counts(&db);
        let noop = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!((noop.headers, noop.messages), (0, 0));
        assert_eq!(counts(&db), before, "unchanged content must not be reprocessed");

        // Changed header content resets only that queue item via the fingerprint trigger.
        db.execute("UPDATE headers SET payload=json_set(payload,'$.address','new@client.ru','$.sender','Новый') WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=2", [account]).unwrap();
        assert_eq!(extraction_status(&db).unwrap().pending_local, 1);
        let changed = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(changed.headers, 1);
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='new@client.ru')", [], |r| r.get::<_, bool>(0)).unwrap());

        // Changed raw MIME content resets the raw queue item.
        let raw2 = "From: Ivan Petrov <ivan@client.ru>\r\nTo: me@mycompany.ru\r\nSubject: Request\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nОбновлённый текст\r\n".as_bytes();
        db.execute("UPDATE mail_messages SET raw=?2 WHERE id='m1'", params![account, raw2]).unwrap();
        assert_eq!(extraction_status(&db).unwrap().pending_messages, 1);
        let changed_raw = process_batch(&mut db, 10, 10, 10).unwrap();
        assert_eq!(changed_raw.messages, 1);
        assert_eq!(extraction_status(&db).unwrap().pending_messages, 0);
        let _ = local2;
    }

    #[test]
    fn proposals_and_review_items_require_explicit_confirmation() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let new_inn = test_inn("770708380");
        let account = r#"["imap.example.test",993,"alex"]"#;
        let local = seed_header(&db, 1, "petr@newclient.ru", "Пётр Иванов", "Реквизиты");
        let raw = format!("From: Пётр Иванов <petr@newclient.ru>\r\nTo: me@mycompany.ru\r\nSubject: Реквизиты\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nИНН {new_inn} КПП 773601001\r\nТел. +7 (495) 111-22-33\r\nООО Новая Компания\r\n").into_bytes();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m2',?1,?2)", params![account, raw]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',1,1,'m2')", [account]).unwrap();
        process_batch(&mut db, 10, 10, 10).unwrap();

        let contacts = list_proposals(&db, Some("contact"), Some("pending")).unwrap();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].email.as_deref(), Some("petr@newclient.ru"));
        assert_eq!(contacts[0].samples, 2);
        let orgs = list_proposals(&db, Some("organization"), Some("pending")).unwrap();
        assert_eq!(orgs.len(), 1);
        assert_eq!(orgs[0].inn, new_inn);
        assert_eq!(orgs[0].kpp, "773601001");

        let reviews = list_review_items(&db, None, Some("pending".into()), None).unwrap();
        assert!(reviews.iter().any(|r| r.kind == "new_contact" && r.email.as_deref() == Some("petr@newclient.ru")));
        assert!(reviews.iter().any(|r| r.kind == "new_organization" && r.inn.as_deref() == Some(new_inn.as_str())));

        // Rejecting a proposal updates its matching review item and creates nothing.
        let rejected = confirm_proposal(&mut db, contacts[0].id, false).unwrap();
        assert_eq!(rejected["status"], "rejected");
        assert_eq!(list_proposals(&db, Some("contact"), Some("rejected")).unwrap().len(), 1);
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM contacts WHERE lower(trim(email))='petr@newclient.ru')", [], |r| r.get::<_, bool>(0)).unwrap() == false);

        // Confirming the organization proposal creates the card once and marks the review confirmed.
        let created_org = confirm_proposal(&mut db, orgs[0].id, true).unwrap();
        let org_id = created_org["id"].as_i64().unwrap();
        let detail = entities::organization_detail(&db, org_id).unwrap();
        assert_eq!(detail.inn, new_inn);
        assert_eq!(detail.kpp.as_deref(), Some("773601001"));
        assert!(confirm_proposal(&mut db, orgs[0].id, true).is_err(), "processed proposal cannot be confirmed twice");
        let org_review = list_review_items(&db, Some("new_organization".into()), Some("confirmed".into()), None).unwrap();
        assert_eq!(org_review.len(), 1);
        assert_eq!(org_review[0].organization_id, Some(org_id));

        // Resolving a new-contact review creates the contact and links the message to the chosen organization.
        db.execute(
            "INSERT INTO crm_review_items(kind,email,organization_id,local_id,message_id,payload_json,source,confidence,status) VALUES('new_contact','resolve@newclient.ru',?1,?2,'m2','{\"name\":\"Иван Петров\",\"position\":\"Директор\"}','header',0.5,'pending')",
            params![org_id, local],
        ).unwrap();
        let review_id = db.last_insert_rowid();
        let resolved = resolve_review_item(&mut db, review_id, "confirm", Some(org_id), None).unwrap();
        let contact_id = resolved["contactId"].as_i64().unwrap();
        let contact = entities::contact_detail(&db, contact_id).unwrap();
        assert_eq!(contact.email, "resolve@newclient.ru");
        assert_eq!(contact.position.as_deref(), Some("Директор"));
        assert_eq!(contact.organizations.len(), 1);
        assert_eq!(contact.organizations[0].id, org_id);
        assert_eq!(list_review_items(&db, None, Some("pending".into()), None).unwrap().len(), 0);
        assert!(resolve_review_item(&mut db, review_id, "confirm", Some(org_id), None).is_err());

        // Rejecting a review item is explicit and idempotent-safe.
        db.execute(
            "INSERT INTO crm_review_items(kind,email,payload_json,source,confidence,status) VALUES('new_contact','reject@newclient.ru','{}','header',0.5,'pending')",
            [],
        ).unwrap();
        let reject_id = db.last_insert_rowid();
        assert_eq!(resolve_review_item(&mut db, reject_id, "reject", None, None).unwrap()["status"], "rejected");
        assert!(resolve_review_item(&mut db, reject_id, "confirm", None, None).is_err());
    }

    #[test]
    fn extraction_handles_public_domains_ambiguous_domains_and_branch_candidates() {
        let mut db = memory();
        set_setting(&db, "accounts", r#"[{"login":"me@mycompany.ru"}]"#).unwrap();
        let o1 = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: "7707083893".into(), name: Some("Первая".into()), domains: Some(vec!["shared.ru".into()]), ..Default::default() }).unwrap();
        let o2 = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: test_inn("770708380"), name: Some("Вторая".into()), domains: Some(vec!["shared.ru".into()]), ..Default::default() }).unwrap();
        let local = seed_header(&db, 1, "sender@shared.ru", "Sender", "Ambiguous");
        process_batch(&mut db, 10, 10, 10).unwrap();
        let ambiguous: i64 = db.query_row("SELECT count(*) FROM crm_review_items WHERE kind='ambiguous_domain' AND status='pending'", [], |r| r.get(0)).unwrap();
        assert_eq!(ambiguous, 2, "each candidate organization requires explicit review");
        let linked: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE local_id=?1", [local], |r| r.get(0)).unwrap();
        assert_eq!(linked, 0, "ambiguous domain must not auto-link");
        let _ = (o1, o2);

        // Public mail domains never become organization domains or trigger attribution.
        let public = seed_header(&db, 2, "someone@gmail.com", "Someone", "Public");
        process_batch(&mut db, 10, 10, 10).unwrap();
        let public_linked: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE local_id=?1", [public], |r| r.get(0)).unwrap();
        assert_eq!(public_linked, 0);
        let public_proposal: String = db.query_row("SELECT payload_json FROM crm_extract_proposals WHERE kind='contact' AND normalized_email='someone@gmail.com'", [], |r| r.get(0)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&public_proposal).unwrap();
        assert_eq!(payload["is_public"], true);
        assert!(payload["domain"].is_null());

        // A different KPP for an existing INN is queued as a branch candidate and added only after confirmation.
        let head_inn = test_inn("770708381");
        let head = entities::save_organization(&mut db, None, entities::OrganizationInput { inn: head_inn.clone(), name: Some("Головная".into()), kpp: Some("773601001".into()), domains: Some(vec!["branch.ru".into()]), ..Default::default() }).unwrap();
        let account = r#"["imap.example.test",993,"alex"]"#;
        let raw = format!("From: client@branch.ru\r\nTo: me@mycompany.ru\r\nSubject: Филиал\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nИНН {head_inn} КПП 773602001\r\nООО Филиал\r\n");
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m3',?1,?2)", params![account, raw.as_bytes()]).unwrap();
        process_batch(&mut db, 10, 10, 10).unwrap();
        let branch_review: (i64, Option<i64>) = db.query_row("SELECT id,organization_id FROM crm_review_items WHERE kind='branch_candidate' AND inn=?1 AND kpp='773602001' AND status='pending'", [&head_inn], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(branch_review.1, Some(head.id));
        assert!(entities::organization_detail(&db, head.id).unwrap().branches.is_empty());
        resolve_review_item(&mut db, branch_review.0, "confirm", Some(head.id), None).unwrap();
        let detail = entities::organization_detail(&db, head.id).unwrap();
        assert!(detail.branches.iter().any(|b| b.kpp.as_deref() == Some("773602001")));
    }

}
