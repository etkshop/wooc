//! Managers, territorial assignment rules, exclusions, labels and optional MOVE.
//! Rules reuse the existing labels and local-first move queue.
use crate::*;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

fn err(e: impl ToString) -> String { e.to_string() }

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ManagerInput {
    pub id: Option<i64>,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub note: Option<String>,
    pub active: Option<bool>,
}

#[tauri::command(async)]
pub(crate) fn crm_list_managers(app_handle: tauri::AppHandle) -> Result<Vec<crate::crm::ManagerDto>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_managers(&db)
}

fn list_managers(db: &Connection) -> Result<Vec<crate::crm::ManagerDto>, String> {
    let mut stmt = db.prepare("SELECT id,name,email,phone,note,active FROM crm_managers ORDER BY active DESC,name COLLATE NOCASE,id").map_err(err)?;
    let rows = stmt.query_map([], |r| Ok(crate::crm::ManagerDto {
        id: r.get(0)?, name: r.get(1)?, email: r.get(2)?, phone: r.get(3)?, note: r.get(4)?, active: r.get::<_, i64>(5)? != 0,
    })).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(crate) fn crm_save_manager(input: ManagerInput, app_handle: tauri::AppHandle) -> Result<crate::crm::ManagerDto, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    save_manager(&db, input)
}

pub(super) fn save_manager(db: &Connection, input: ManagerInput) -> Result<crate::crm::ManagerDto, String> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 160 {
        return Err("Укажите имя менеджера (до 160 символов)".into());
    }
    let email = match input.email.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(crate::crm::normalize_email(raw).ok_or_else(|| "Некорректный email".to_string())?),
        None => None,
    };
    let phone = input.phone.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let note = input.note.as_deref().unwrap_or("").trim().to_string();
    let active = if input.active.unwrap_or(true) { 1 } else { 0 };
    let id = if let Some(id) = input.id {
        let changed = db.execute("UPDATE crm_managers SET name=?2,email=?3,phone=?4,note=?5,active=?6,updated_at=unixepoch() WHERE id=?1",
            params![id, name, email, phone, note, active]).map_err(err)?;
        if changed == 0 { return Err("Менеджер не найден".into()); }
        id
    } else {
        db.execute("INSERT INTO crm_managers(name,email,phone,note,active) VALUES(?1,?2,?3,?4,?5)",
            params![name, email, phone, note, active]).map_err(err)?;
        db.last_insert_rowid()
    };
    if active == 0 {
        let auto_orgs: Vec<i64> = {
            let mut stmt = db.prepare("SELECT o.id FROM organizations o JOIN crm_field_sources s ON s.entity_type='organization' AND s.entity_id=o.id AND s.field='manager_id' AND s.source='auto' WHERE o.manager_id=?1 AND o.archived_at IS NULL AND o.merged_into_id IS NULL").map_err(err)?;
            let rows = stmt.query_map([id], |r| r.get(0)).map_err(err)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(err)?
        };
        for oid in auto_orgs { assign_manager_for_region_auto(db, oid)?; }
    }
    db.query_row("SELECT id,name,email,phone,note,active FROM crm_managers WHERE id=?1", [id], |r| Ok(crate::crm::ManagerDto {
        id: r.get(0)?, name: r.get(1)?, email: r.get(2)?, phone: r.get(3)?, note: r.get(4)?, active: r.get::<_, i64>(5)? != 0,
    })).map_err(err)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct RuleInput {
    pub id: Option<i64>,
    pub name: String,
    pub enabled: Option<bool>,
    pub priority: Option<i64>,
    pub kind: String,
    pub organization_id: Option<i64>,
    pub region: Option<String>,
    pub federal_district: Option<String>,
    pub city: Option<String>,
    pub manager_id: i64,
    pub auto_move: Option<bool>,
    pub target_folder: Option<String>,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuleDto {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub priority: i64,
    pub kind: String,
    pub organization_id: Option<i64>,
    pub region: Option<String>,
    pub federal_district: Option<String>,
    pub city: Option<String>,
    pub manager_id: i64,
    pub manager_name: String,
    pub auto_move: bool,
    pub target_folder: Option<String>,
    pub auto_move_baseline_id: i64,
}

fn rule_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RuleDto> {
    Ok(RuleDto {
        id: r.get(0)?, name: r.get(1)?, enabled: r.get::<_, i64>(2)? != 0, priority: r.get(3)?,
        kind: r.get(4)?, organization_id: r.get(5)?, region: r.get(6)?, federal_district: r.get(7)?,
        city: r.get(8)?, manager_id: r.get(9)?, manager_name: r.get(10)?, auto_move: r.get::<_, i64>(11)? != 0,
        target_folder: r.get(12)?, auto_move_baseline_id: r.get(13)?,
    })
}

fn list_rules(db: &Connection) -> Result<Vec<RuleDto>, String> {
    let mut stmt = db.prepare("SELECT r.id,r.name,r.enabled,r.priority,r.kind,r.organization_id,r.region,r.federal_district,r.city,r.manager_id,m.name,r.auto_move,r.target_folder,r.auto_move_baseline_id FROM crm_assignment_rules r JOIN crm_managers m ON m.id=r.manager_id ORDER BY r.priority,r.id").map_err(err)?;
    let rows = stmt.query_map([], rule_from_row).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[tauri::command(async)]
pub(crate) fn crm_list_assignment_rules(app_handle: tauri::AppHandle) -> Result<Vec<RuleDto>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    list_rules(&db)
}

fn clean_field(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

fn queue_org_messages(db: &Connection, org_id: i64) -> Result<(), String> {
    db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) SELECT local_id FROM crm_local_organizations WHERE organization_id=?1", [org_id]).map_err(err)?;
    db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) SELECT local_mail_id FROM crm_assignment_state WHERE organization_id=?1", [org_id]).map_err(err)?;
    db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) SELECT l.id FROM organization_messages om JOIN mail_locations ml ON ml.message_id=om.message_id JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid WHERE om.organization_id=?1", [org_id]).map_err(err)?;
    Ok(())
}

pub(super) fn set_manager_source(db: &Connection, org_id: i64, source: Option<&str>) -> Result<(), String> {
    match source {
        Some(source) => {
            db.execute(
                "INSERT INTO crm_field_sources(entity_type,entity_id,field,source,confidence,updated_at) VALUES('organization',?1,'manager_id',?2,1.0,unixepoch())
                 ON CONFLICT(entity_type,entity_id,field) DO UPDATE SET source=excluded.source,confidence=excluded.confidence,updated_at=unixepoch()",
                params![org_id, source],
            )
            .map_err(err)?;
        }
        None => {
            db.execute(
                "DELETE FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='manager_id'",
                [org_id],
            )
            .map_err(err)?;
        }
    }
    Ok(())
}

#[tauri::command(async)]
pub(crate) fn crm_save_assignment_rule(input: RuleInput, app_handle: tauri::AppHandle) -> Result<RuleDto, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    save_rule(&mut db, input)
}

pub(super) fn save_rule(db: &mut Connection, input: RuleInput) -> Result<RuleDto, String> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 140 { return Err("Укажите название правила (до 140 символов)".into()); }
    if !matches!(input.kind.as_str(), "organization" | "territory") { return Err("Неизвестный тип правила".into()); }
    if input.kind == "organization" {
        let oid = input.organization_id.unwrap_or(0);
        if oid <= 0 { return Err("Выберите организацию для правила".into()); }
        let org_exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1)", [oid], |r| r.get(0)).map_err(err)?;
        if !org_exists { return Err("Организация не найдена".into()); }
        if input.region.is_some() || input.federal_district.is_some() || input.city.is_some() {
            return Err("Правило организации не должно содержать территориальные условия".into());
        }
    } else if input.organization_id.is_some() {
        return Err("Территориальное правило не привязывается к организации".into());
    }
    let region = clean_field(&input.region).map(|v| crate::crm::normalize_region(&v).unwrap_or(v));
    let district = clean_field(&input.federal_district);
    let city = clean_field(&input.city);
    if input.kind == "territory" && region.is_none() && district.is_none() && city.is_none() {
        return Err("Укажите регион, федеральный округ или город".into());
    }
    let manager_ok: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM crm_managers WHERE id=?1 AND active=1)", [input.manager_id], |r| r.get(0)).map_err(err)?;
    if !manager_ok { return Err("Ответственный менеджер не найден или неактивен".into()); }
    let auto_move = input.auto_move.unwrap_or(false);
    let target = clean_field(&input.target_folder);
    if auto_move {
        let Some(target) = target.as_deref() else { return Err("Для автоматического перемещения укажите папку".into()); };
        if stage3::forbidden_rule_target(target) {
            return Err("Недопустимая папка для автоматического перемещения".into());
        }
    }
    let enabled = if input.enabled.unwrap_or(true) { 1 } else { 0 };
    let priority = input.priority.unwrap_or(100).clamp(-100000, 100000);
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    if input.kind == "territory" {
        if let Some(rv) = region.as_deref() {
            let key = crate::crm::normalize_region(rv).unwrap_or_else(|| rv.trim().to_lowercase());
            let current_id = input.id.unwrap_or(0);
            let rows: Vec<(i64, String)> = {
                let mut stmt = tx.prepare("SELECT id,region FROM crm_assignment_rules WHERE kind='territory' AND region IS NOT NULL AND id<>?1").map_err(err)?;
                let mapped = stmt.query_map([current_id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
                mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
            };
            for (_, raw) in rows {
                let other = crate::crm::normalize_region(&raw).unwrap_or_else(|| raw.trim().to_lowercase());
                if other.eq_ignore_ascii_case(&key) {
                    return Err("Регион уже закреплён за другой группой".into());
                }
            }
        }
    }
    let existing_auto: Option<(i64, Option<String>, i64)> = if let Some(id) = input.id {
        tx.query_row("SELECT auto_move,target_folder,auto_move_baseline_id FROM crm_assignment_rules WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(err)?
            .ok_or_else(|| "Правило не найдено".to_string()).map(Some)?
    } else { None };
    let baseline = if auto_move {
        if let Some((old_auto, old_target, old_baseline)) = &existing_auto {
            if *old_auto != 0 && old_target.as_deref() == target.as_deref() && *old_baseline > 0 {
                *old_baseline
            } else {
                // Explicit enabling starts from the current archive boundary; old mail is not moved in bulk.
                tx.query_row("SELECT coalesce(max(id),0) FROM local_mail", [], |r| r.get(0)).unwrap_or(0)
            }
        } else {
            tx.query_row("SELECT coalesce(max(id),0) FROM local_mail", [], |r| r.get(0)).unwrap_or(0)
        }
    } else { 0 };
    let (org_id, region_v, district_v, city_v) = if input.kind == "organization" {
        (input.organization_id, None, None, None)
    } else { (None, region, district, city) };
    let id = if let Some(id) = input.id {
        let changed = tx.execute(
            "UPDATE crm_assignment_rules SET name=?2,enabled=?3,priority=?4,kind=?5,organization_id=?6,region=?7,federal_district=?8,city=?9,manager_id=?10,auto_move=?11,target_folder=?12,auto_move_baseline_id=?13,updated_at=unixepoch() WHERE id=?1",
            params![id, name, enabled, priority, input.kind, org_id, region_v, district_v, city_v, input.manager_id, if auto_move {1} else {0}, target, baseline],
        ).map_err(err)?;
        if changed == 0 { return Err("Правило не найдено".into()); }
        id
    } else {
        tx.execute(
            "INSERT INTO crm_assignment_rules(name,enabled,priority,kind,organization_id,region,federal_district,city,manager_id,auto_move,target_folder,auto_move_baseline_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![name, enabled, priority, input.kind, org_id, region_v, district_v, city_v, input.manager_id, if auto_move {1} else {0}, target, baseline],
        ).map_err(err)?;
        tx.last_insert_rowid()
    };
    // Re-evaluate affected organizations; never executes MOVE here.
    if let Some(org_id) = org_id {
        assign_manager_for_region_auto(&tx, org_id)?;
        queue_org_messages(&tx, org_id)?;
    }
    if input.kind == "territory" {
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT id FROM organizations WHERE archived_at IS NULL AND merged_into_id IS NULL").map_err(err)?;
            let mapped = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(err)?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(err)?
        };
        for oid in ids {
            assign_manager_for_region_auto(&tx, oid)?;
            queue_org_messages(&tx, oid)?;
        }
    }
    let dto = tx.query_row("SELECT r.id,r.name,r.enabled,r.priority,r.kind,r.organization_id,r.region,r.federal_district,r.city,r.manager_id,m.name,r.auto_move,r.target_folder,r.auto_move_baseline_id FROM crm_assignment_rules r JOIN crm_managers m ON m.id=r.manager_id WHERE r.id=?1", [id], rule_from_row).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(dto)
}

#[tauri::command(async)]
pub(crate) fn crm_delete_assignment_rule(id: i64, app_handle: tauri::AppHandle) -> Result<(), String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    delete_rule(&mut db, id)
}

fn delete_rule(db: &mut Connection, id: i64) -> Result<(), String> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let row: Option<(String, Option<i64>)> = tx
        .query_row("SELECT kind,organization_id FROM crm_assignment_rules WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(err)?;
    let Some((kind, organization_id)) = row else { return Ok(()); };
    let mut affected: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT DISTINCT organization_id FROM crm_assignment_state WHERE rule_id=?1 ORDER BY organization_id").map_err(err)?;
        let rows = stmt.query_map([id], |r| r.get(0)).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    if let Some(oid) = organization_id {
        if !affected.contains(&oid) { affected.push(oid); }
    }
    tx.execute("DELETE FROM crm_assignment_rules WHERE id=?1", [id]).map_err(err)?;
    if kind == "territory" {
        let mut stmt = tx.prepare("SELECT id FROM organizations WHERE archived_at IS NULL AND merged_into_id IS NULL ORDER BY id").map_err(err)?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(err)?;
        for oid in rows {
            let oid = oid.map_err(err)?;
            if !affected.contains(&oid) { affected.push(oid); }
        }
    }
    for oid in affected {
        assign_manager_for_region_auto(&tx, oid)?;
        queue_org_messages(&tx, oid)?;
    }
    tx.commit().map_err(err)?;
    Ok(())
}

#[tauri::command(async)]
pub(crate) fn crm_set_organization_manager(organization_id: i64, manager_id: Option<i64>, app_handle: tauri::AppHandle) -> Result<(), String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    if let Some(mid) = manager_id {
        if mid > 0 {
            let ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM crm_managers WHERE id=?1 AND active=1)", [mid], |r| r.get(0)).map_err(err)?;
            if !ok { return Err("Менеджер не найден или неактивен".into()); }
        }
    }
    let value = manager_id.filter(|v| *v > 0);
    let changed = tx.execute("UPDATE organizations SET manager_id=?2,updated_at=unixepoch() WHERE id=?1", params![organization_id, value]).map_err(err)?;
    if changed == 0 { return Err("Организация не найдена".into()); }
    if value.is_some() {
        set_manager_source(&tx, organization_id, Some("manual"))?;
    } else {
        set_manager_source(&tx, organization_id, None)?;
        assign_manager_for_region_auto(&tx, organization_id)?;
    }
    // The pending worker re-resolves every linked message from organizations.manager_id,
    // removes the previous automatic manager label and applies the manual assignment.
    queue_org_messages(&tx, organization_id)?;
    tx.commit().map_err(err)?;
    Ok(())
}

#[tauri::command(async)]
pub(crate) fn crm_set_assignment_exclusion(organization_id: i64, excluded: bool, reason: Option<String>, app_handle: tauri::AppHandle) -> Result<(), String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    set_assignment_exclusion(&mut db, organization_id, excluded, reason)
}

fn set_assignment_exclusion(db: &mut Connection, organization_id: i64, excluded: bool, reason: Option<String>) -> Result<(), String> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1)", [organization_id], |r| r.get(0)).map_err(err)?;
    if !exists { return Err("Организация не найдена".into()); }
    if excluded {
        tx.execute("INSERT INTO crm_assignment_exclusions(organization_id,reason) VALUES(?1,?2) ON CONFLICT(organization_id) DO UPDATE SET reason=excluded.reason",
            params![organization_id, reason.unwrap_or_default().trim()]).map_err(err)?;
    } else {
        tx.execute("DELETE FROM crm_assignment_exclusions WHERE organization_id=?1", [organization_id]).map_err(err)?;
    }
    queue_org_messages(&tx, organization_id)?;
    tx.commit().map_err(err)?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RulePreviewItem {
    pub organization_id: i64,
    pub organization_name: String,
    pub region: Option<String>,
    pub city: Option<String>,
    pub manager_name: Option<String>,
    pub source: String,
    pub messages: i64,
    pub new_messages: i64,
    pub target_folder: Option<String>,
    pub auto_move: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RulePreview {
    pub rule: Option<RuleDto>,
    pub items: Vec<RulePreviewItem>,
    pub total_messages: i64,
    pub total_new_messages: i64,
    pub would_move: i64,
}

fn resolve_assignment(db: &Connection, org_id: i64) -> Result<Option<(i64, Option<i64>, &'static str)>, String> {
    let (manager_id, region, district, city): (Option<i64>, Option<String>, Option<String>, Option<String>) = db.query_row(
        "SELECT manager_id,region,federal_district,city FROM organizations WHERE id=?1", [org_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    ).map_err(err)?;
    let manager_source: Option<String> = db.query_row(
        "SELECT source FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='manager_id'",
        [org_id], |r| r.get(0),
    ).optional().map_err(err)?;
    // 1. Manual assignment and exclusions have the highest priority.
    // Legacy manager_id rows without an auto marker are treated as manually assigned.
    if let Some(mid) = manager_id {
        if manager_source.as_deref() != Some("auto") {
            return Ok(Some((mid, None, "manual")));
        }
    }
    let excluded: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM crm_assignment_exclusions WHERE organization_id=?1)", [org_id], |r| r.get(0)).map_err(err)?;
    if excluded {
        return Ok(None);
    }
    // 2. Explicit organization rule.
    let org_rule: Option<(i64, i64)> = db.query_row(
        "SELECT id,manager_id FROM crm_assignment_rules WHERE enabled=1 AND kind='organization' AND organization_id=?1 ORDER BY priority,id LIMIT 1", [org_id], |r| Ok((r.get(0)?, r.get(1)?))
    ).optional().map_err(err)?;
    if let Some((rid, mid)) = org_rule {
        let active: bool = db.query_row("SELECT active=1 FROM crm_managers WHERE id=?1", [mid], |r| r.get(0)).unwrap_or(false);
        if active { return Ok(Some((mid, Some(rid), "organization"))); }
    }
    // 3. Territorial rule only when fields are unambiguous and all populated conditions match.
    let region_n = region.as_deref().and_then(crate::crm::normalize_region).map(|s| s.to_lowercase())
        .or_else(|| region.as_deref().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()));
    let city_n = city.as_deref().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let district_n = district.as_deref().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    if region_n.is_none() && city_n.is_none() && district_n.is_none() {
        return Ok(None);
    }
    let mut stmt = db.prepare("SELECT id,manager_id,region,federal_district,city FROM crm_assignment_rules WHERE enabled=1 AND kind='territory' ORDER BY priority,id").map_err(err)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?))).map_err(err)?;
    for row in rows {
        let (rid, mid, rr, dd, cc) = row.map_err(err)?;
        let active: bool = db.query_row("SELECT active=1 FROM crm_managers WHERE id=?1", [mid], |r| r.get(0)).unwrap_or(false);
        if !active { continue; }
        let region_ok = match rr.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            None => true,
            Some(c) => {
                let rule_region = crate::crm::normalize_region(c).unwrap_or_else(|| c.to_lowercase()).to_lowercase();
                region_n.as_deref() == Some(rule_region.as_str())
            }
        };
        let plain = |cond: &Option<String>, value: &Option<String>| -> bool {
            match cond.as_deref().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()) {
                None => true,
                Some(c) => value.as_deref() == Some(c.as_str()),
            }
        };
        if region_ok && plain(&dd, &district_n) && plain(&cc, &city_n) {
            return Ok(Some((mid, Some(rid), "territory")));
        }
    }
    Ok(None)
}

/// Recomputes the organization's manager from current rules unless it was assigned manually.
/// Unknown regions and organizations without a matching rule stay unassigned.
pub(super) fn assign_manager_for_region_auto(db: &Connection, org_id: i64) -> Result<(), String> {
    let row: Option<(Option<i64>, Option<String>, Option<i64>)> = db.query_row(
        "SELECT manager_id,(SELECT source FROM crm_field_sources WHERE entity_type='organization' AND entity_id=organizations.id AND field='manager_id'),archived_at FROM organizations WHERE id=?1",
        [org_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional().map_err(err)?;
    let Some((manager_id, source, archived_at)) = row else { return Ok(()); };
    if archived_at.is_some() { return Ok(()); }
    if source.as_deref() == Some("manual") { return Ok(()); }
    if manager_id.is_some() && source.as_deref() != Some("auto") { return Ok(()); }
    let resolved = resolve_assignment(db, org_id)?;
    let new_manager = resolved.map(|(mid, _, _)| mid);
    let new_source = if new_manager.is_some() { Some("auto") } else { None };
    if manager_id == new_manager && source.as_deref() == new_source { return Ok(()); }
    db.execute("UPDATE organizations SET manager_id=?2,updated_at=unixepoch() WHERE id=?1", params![org_id, new_manager]).map_err(err)?;
    set_manager_source(db, org_id, new_source)?;
    queue_org_messages(db, org_id)?;
    Ok(())
}

fn ensure_manager_label(db: &Connection, _manager_id: i64, manager_name: &str) -> Result<i64, String> {
    let name = format!("Ответственный: {}", manager_name.trim());
    let existing: Option<i64> = db.query_row("SELECT id FROM labels WHERE name=?1 COLLATE NOCASE", [&name], |r| r.get(0)).optional().map_err(err)?;
    if let Some(id) = existing { return Ok(id); }
    db.execute("INSERT OR IGNORE INTO labels(name,color) VALUES(?1,'#5271ff')", [&name]).map_err(err)?;
    db.query_row("SELECT id FROM labels WHERE name=?1 COLLATE NOCASE", [&name], |r| r.get(0)).map_err(err)
}

/// Processes queued assignments in small transactions. Labels are idempotent.
/// MOVE is only enqueued for explicit auto_move rules and messages newer than the rule baseline.
pub(super) fn process_assignment_pending(db: &mut Connection, limit: usize) -> Result<usize, String> {
    let limit = limit.clamp(1, 200) as i64;
    let ids: Vec<i64> = {
        let mut stmt = db.prepare("SELECT p.local_mail_id FROM crm_assignment_pending p JOIN local_mail l ON l.id=p.local_mail_id ORDER BY p.created_at,l.id LIMIT ?1").map_err(err)?;
        let rows = stmt.query_map([limit], |r| r.get(0)).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)?
    };
    let mut processed = 0usize;
    for local_id in ids {
        let org_ids: Vec<i64> = {
            let mut stmt = db.prepare("SELECT organization_id FROM (SELECT organization_id FROM crm_local_organizations WHERE local_id=?1 UNION SELECT organization_id FROM crm_assignment_state WHERE local_mail_id=?1) WHERE NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=organization_id) ORDER BY organization_id").map_err(err)?;
            let rows = stmt.query_map([local_id], |r| r.get(0)).map_err(err)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(err)?
        };
        let mut resolution: Option<(i64, Option<i64>, i64, &'static str)> = None;
        if org_ids.len() == 1 {
            let org_id = org_ids[0];
            if let Some((mid, rid, source)) = resolve_assignment(db, org_id)? {
                resolution = Some((org_id, rid, mid, source));
            }
        } else if org_ids.len() > 1 {
            // Ambiguous organization membership: never auto-assign.
            let mut rv = db.prepare("INSERT INTO crm_review_items(kind,email,organization_id,payload_json,source,confidence,status) VALUES('ambiguous_organization',NULL,?1,?2,'assignment',0.4,'pending') ON CONFLICT DO NOTHING").map_err(err)?;
            let payload = serde_json::json!({"local_mail_id": local_id, "organizations": org_ids});
            rv.execute(params![org_ids[0], payload.to_string()]).map_err(err)?;
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        if let Some((org_id, rule_id, manager_id, source)) = resolution {
            let (manager_name, auto_move, target, baseline): (String, i64, Option<String>, i64) = {
                let name: String = tx.query_row("SELECT name FROM crm_managers WHERE id=?1", [manager_id], |r| r.get(0)).unwrap_or_default();
                if let Some(rid) = rule_id {
                    let row: Option<(i64, Option<String>, i64)> = tx.query_row("SELECT auto_move,target_folder,auto_move_baseline_id FROM crm_assignment_rules WHERE id=?1", [rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(err)?;
                    row.map(|(a,t,b)| (name.clone(), a, t, b)).unwrap_or((name, 0, None, 0))
                } else { (name, 0, None, 0) }
            };
            let label_id = if !manager_name.is_empty() { Some(ensure_manager_label(&tx, manager_id, &manager_name)?) } else { None };
            let (old_label_id, moved_folder): (Option<i64>, Option<String>) = tx.query_row(
                "SELECT label_id,moved_folder FROM crm_assignment_state WHERE local_mail_id=?1", [local_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ).optional().map_err(err)?.unwrap_or((None, None));
            let old = tx.execute(
                "INSERT INTO crm_assignment_state(local_mail_id,organization_id,manager_id,rule_id,label_id,source,updated_at) VALUES(?1,?2,?3,?4,?5,?6,unixepoch())
                 ON CONFLICT(local_mail_id) DO UPDATE SET organization_id=excluded.organization_id,manager_id=excluded.manager_id,rule_id=excluded.rule_id,label_id=excluded.label_id,source=excluded.source,updated_at=excluded.updated_at",
                params![local_id, org_id, manager_id, rule_id, label_id, source],
            ).map_err(err)?;
            // Remove only the previous automatic manager label tracked in assignment state; user labels stay intact.
            if let Some(old_lid) = old_label_id {
                if Some(old_lid) != label_id {
                    tx.execute("DELETE FROM mail_labels WHERE mail_id=?1 AND label_id=?2", params![local_id, old_lid]).map_err(err)?;
                }
            }
            if let Some(lid) = label_id {
                tx.execute("INSERT OR IGNORE INTO mail_labels(mail_id,label_id) VALUES(?1,?2)", params![local_id, lid]).map_err(err)?;
            }
            tx.execute("DELETE FROM crm_assignment_pending WHERE local_mail_id=?1", [local_id]).map_err(err)?;
            let mut want_move = None;
            if auto_move != 0 {
                if let Some(target) = target.as_deref() {
                    if !stage3::forbidden_rule_target(target) && local_id > baseline && moved_folder.as_deref() != Some(target) {
                        let current: Option<String> = tx.query_row("SELECT local_folder FROM local_mail WHERE id=?1", [local_id], |r| r.get(0)).optional().map_err(err)?;
                        if current.as_deref() != Some(target) { want_move = Some(target.to_string()); }
                    }
                }
            }
            tx.commit().map_err(err)?;
            if let Some(target) = want_move {
                match local::enqueue(db, local_id, &target) {
                    Ok(_) => {
                        let _ = db.execute("UPDATE crm_assignment_state SET moved_at=unixepoch(),moved_folder=?2,updated_at=unixepoch() WHERE local_mail_id=?1", params![local_id, target]);
                    }
                    Err(_) => {
                        let _ = db.execute("INSERT OR IGNORE INTO crm_review_items(kind,organization_id,payload_json,source,confidence,status) VALUES('move_rejected',?1,?2,'assignment',0.5,'pending')", params![org_id, serde_json::json!({"local_mail_id": local_id, "target": target}).to_string()]);
                    }
                }
            }
            let _ = old;
            processed += 1;
        } else {
            // No manager applies (excluded, rules removed or organization unlinked):
            // remove the previous automatic manager label and state. Manual assignment is
            // always re-derived from organizations.manager_id, so no sticky state remains.
            let old_label: Option<i64> = tx.query_row(
                "SELECT label_id FROM crm_assignment_state WHERE local_mail_id=?1", [local_id],
                |r| r.get(0),
            ).optional().map_err(err)?.flatten();
            if let Some(old_lid) = old_label {
                tx.execute("DELETE FROM mail_labels WHERE mail_id=?1 AND label_id=?2", params![local_id, old_lid]).map_err(err)?;
            }
            tx.execute("DELETE FROM crm_assignment_state WHERE local_mail_id=?1", [local_id]).map_err(err)?;
            tx.execute("DELETE FROM crm_assignment_pending WHERE local_mail_id=?1", [local_id]).map_err(err)?;
            tx.commit().map_err(err)?;
        }
    }
    Ok(processed)
}

fn preview_for_rule(db: &Connection, rule: &RuleDto) -> Result<(Vec<RulePreviewItem>, i64, i64, i64), String> {
    let mut org_ids = Vec::new();
    if rule.kind == "organization" {
        if let Some(id) = rule.organization_id { org_ids.push(id); }
    } else {
        let mut stmt = db.prepare("SELECT id FROM organizations WHERE archived_at IS NULL AND merged_into_id IS NULL ORDER BY id").map_err(err)?;
        let all = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(err)?.collect::<Result<Vec<_>, _>>().map_err(err)?;
        for id in all {
            if let Some((mid, rid, source)) = resolve_assignment(db, id)? {
                if source == "territory" && rid == Some(rule.id) && mid == rule.manager_id { org_ids.push(id); }
            }
        }
    }
    let mut items = Vec::new();
    let mut total = 0i64;
    let mut total_new = 0i64;
    let mut would_move = 0i64;
    for org_id in org_ids {
        let (name, region, city): (String, Option<String>, Option<String>) = db.query_row("SELECT coalesce(name,short_name,inn),region,city FROM organizations WHERE id=?1", [org_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(err)?;
        let messages: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE organization_id=?1", [org_id], |r| r.get(0)).unwrap_or(0);
        let new_messages: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations WHERE organization_id=?1 AND local_id>?2", params![org_id, rule.auto_move_baseline_id], |r| r.get(0)).unwrap_or(0);
        let nm: Option<String> = db.query_row("SELECT name FROM crm_managers WHERE id=?1", [rule.manager_id], |r| r.get(0)).optional().map_err(err)?;
        let moves = if rule.auto_move { new_messages } else { 0 };
        total += messages;
        total_new += new_messages;
        would_move += moves;
        items.push(RulePreviewItem { organization_id: org_id, organization_name: name, region, city, manager_name: nm, source: rule.kind.clone(), messages, new_messages, target_folder: rule.target_folder.clone(), auto_move: rule.auto_move });
    }
    Ok((items, total, total_new, would_move))
}

#[tauri::command(async)]
pub(crate) fn crm_preview_assignment_rule(rule_id: Option<i64>, input: Option<RuleInput>, app_handle: tauri::AppHandle) -> Result<RulePreview, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let rule = if let Some(id) = rule_id {
        let mut stmt = db.prepare("SELECT r.id,r.name,r.enabled,r.priority,r.kind,r.organization_id,r.region,r.federal_district,r.city,r.manager_id,m.name,r.auto_move,r.target_folder,r.auto_move_baseline_id FROM crm_assignment_rules r JOIN crm_managers m ON m.id=r.manager_id WHERE r.id=?1").map_err(err)?;
        stmt.query_row([id], rule_from_row).optional().map_err(err)?.ok_or_else(|| "Правило не найдено".to_string())?
    } else {
        let inp = input.ok_or_else(|| "Укажите правило".to_string())?;
        let manager_name: String = db.query_row("SELECT name FROM crm_managers WHERE id=?1", [inp.manager_id], |r| r.get(0)).unwrap_or_default();
        RuleDto {
            id: 0, name: inp.name, enabled: inp.enabled.unwrap_or(true), priority: inp.priority.unwrap_or(100), kind: inp.kind,
            organization_id: inp.organization_id, region: clean_field(&inp.region), federal_district: clean_field(&inp.federal_district), city: clean_field(&inp.city),
            manager_id: inp.manager_id, manager_name, auto_move: inp.auto_move.unwrap_or(false), target_folder: clean_field(&inp.target_folder),
            auto_move_baseline_id: db.query_row("SELECT coalesce(max(id),0) FROM local_mail", [], |r| r.get(0)).unwrap_or(0),
        }
    };
    let (items, total_messages, total_new_messages, would_move) = preview_for_rule(&db, &rule)?;
    Ok(RulePreview { rule: Some(rule), items, total_messages, total_new_messages, would_move })
}

#[tauri::command(async)]
pub(crate) fn crm_apply_assignment_rule(rule_id: i64, app_handle: tauri::AppHandle) -> Result<crate::crm::BatchStats, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    let org_id: Option<i64> = db.query_row("SELECT organization_id FROM crm_assignment_rules WHERE id=?1", [rule_id], |r| r.get(0)).optional().map_err(err)?.flatten();
    if let Some(oid) = org_id { queue_org_messages(&db, oid)?; }
    else {
        let mut stmt = db.prepare("SELECT id FROM organizations WHERE archived_at IS NULL AND merged_into_id IS NULL").map_err(err)?;
        let ids = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(err)?.collect::<Result<Vec<_>, _>>().map_err(err)?;
        for oid in ids { queue_org_messages(&db, oid)?; }
    }
    let assignments = process_assignment_pending(&mut db, 500)?;
    Ok(crate::crm::BatchStats { assignments, ..Default::default() })
}

#[cfg(test)]
pub(super) fn set_org_manager_for_tests(db: &Connection, organization_id: i64, manager_id: Option<i64>) -> Result<(), String> {
    let value = manager_id.filter(|v| *v > 0);
    let changed = db.execute("UPDATE organizations SET manager_id=?2,updated_at=unixepoch() WHERE id=?1", params![organization_id, value]).map_err(err)?;
    if changed == 0 { return Err("Организация не найдена".into()); }
    if value.is_some() {
        set_manager_source(db, organization_id, Some("manual"))?;
    } else {
        set_manager_source(db, organization_id, None)?;
        assign_manager_for_region_auto(db, organization_id)?;
    }
    queue_org_messages(db, organization_id)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        open_cache(std::path::Path::new(":memory:")).unwrap()
    }

    fn manager(db: &Connection, name: &str) -> crate::crm::ManagerDto {
        save_manager(db, ManagerInput { name: name.into(), ..Default::default() }).unwrap()
    }

    fn inn(prefix: &str) -> String {
        let weights = [2u32, 4, 10, 3, 5, 9, 4, 6, 8];
        let sum: u32 = prefix.chars().zip(weights).map(|(c, w)| c.to_digit(10).unwrap() * w).sum();
        format!("{prefix}{}", sum % 11 % 10)
    }

    fn org(db: &mut Connection, inn: &str, region: Option<&str>, city: Option<&str>, district: Option<&str>) -> i64 {
        crate::crm::entities::save_organization(
            db,
            None,
            crate::crm::entities::OrganizationInput {
                inn: inn.into(),
                name: Some(format!("ООО {inn}")),
                region: region.map(str::to_string),
                city: city.map(str::to_string),
                federal_district: district.map(str::to_string),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    }

    fn mail(db: &Connection, uid: u32, local_folder: &str) -> i64 {
        let payload = serde_json::json!({
            "account": "acct", "folder": "INBOX", "validity": 1, "uid": uid, "key": format!("1:{uid}"),
            "sender": "Клиент", "address": "client@example.test", "subject": "Письмо", "date": "",
            "message_id": format!("<{uid}@example.test>"), "unread": false, "starred": false
        });
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('acct','INBOX',1,?1,?2,?3)",
            params![uid, payload.to_string(), uid],
        )
        .unwrap();
        let id: i64 = db
            .query_row("SELECT id FROM local_mail WHERE account='acct' AND folder='INBOX' AND validity=1 AND uid=?1", [uid], |r| r.get(0))
            .unwrap();
        if local_folder != "INBOX" {
            db.execute("UPDATE local_mail SET local_folder=?2 WHERE id=?1", params![id, local_folder]).unwrap();
        }
        id
    }

    fn link(db: &Connection, local_id: i64, org_id: i64) {
        db.execute(
            "INSERT OR IGNORE INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')",
            params![local_id, org_id],
        )
        .unwrap();
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [local_id]).unwrap();
    }

    fn rule(db: &mut Connection, input: RuleInput) -> RuleDto {
        save_rule(db, input).unwrap()
    }

    fn state(db: &Connection, local_id: i64) -> Option<(i64, Option<i64>, String, Option<i64>)> {
        db.query_row(
            "SELECT organization_id,manager_id,source,label_id FROM crm_assignment_state WHERE local_mail_id=?1",
            [local_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .unwrap()
    }

    fn label_ids(db: &Connection, local_id: i64) -> Vec<i64> {
        let mut stmt = db.prepare("SELECT label_id FROM mail_labels WHERE mail_id=?1 ORDER BY label_id").unwrap();
        stmt.query_map([local_id], |r| r.get(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap()
    }

    fn label_id(db: &Connection, name: &str) -> i64 {
        db.query_row("SELECT id FROM labels WHERE name=?1", [name], |r| r.get(0)).unwrap()
    }

    #[test]
    fn manual_assignment_and_exclusion_priority_and_label_cleanup() {
        let mut db = memory();
        let a = manager(&db, "Анна");
        let b = manager(&db, "Борис");
        let org_id = org(&mut db, "7707083893", Some("Москва"), Some("Москва"), None);
        rule(&mut db, RuleInput { name: "Москва".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: a.id, ..Default::default() });
        let m = mail(&db, 1, "INBOX");
        link(&db, m, org_id);
        assert_eq!(process_assignment_pending(&mut db, 10).unwrap(), 1);
        let (_, mid, source, lid) = state(&db, m).unwrap();
        assert_eq!((mid, source.as_str()), (Some(a.id), "territory"));
        assert_eq!(lid, Some(label_id(&db, "Ответственный: Анна")));

        // A user label must survive automatic label replacement.
        db.execute("INSERT INTO labels(name,color) VALUES('VIP','#ff0000')", []).unwrap();
        let vip = label_id(&db, "VIP");
        db.execute("INSERT INTO mail_labels(mail_id,label_id) VALUES(?1,?2)", params![m, vip]).unwrap();

        // Manual assignment wins over the territorial rule and replaces only the tracked automatic label.
        set_org_manager_for_tests(&db, org_id, Some(b.id)).unwrap();
        assert_eq!(process_assignment_pending(&mut db, 10).unwrap(), 1);
        let (_, mid, source, lid) = state(&db, m).unwrap();
        assert_eq!((mid, source.as_str()), (Some(b.id), "manual"));
        assert_eq!(lid, Some(label_id(&db, "Ответственный: Борис")));
        let ids = label_ids(&db, m);
        assert!(ids.contains(&label_id(&db, "Ответственный: Борис")));
        assert!(ids.contains(&vip));
        assert!(!ids.contains(&label_id(&db, "Ответственный: Анна")));

        // Exclusion blocks automatic assignment, but an explicit manual manager still wins.
        set_assignment_exclusion(&mut db, org_id, true, Some("не распределять".into())).unwrap();
        assert_eq!(process_assignment_pending(&mut db, 10).unwrap(), 1);
        assert_eq!(state(&db, m).unwrap().2, "manual");

        // Clearing the manual manager leaves the excluded organization unassigned and removes the automatic label.
        set_org_manager_for_tests(&db, org_id, None).unwrap();
        assert_eq!(process_assignment_pending(&mut db, 10).unwrap(), 0);
        assert!(state(&db, m).is_none());
        assert_eq!(label_ids(&db, m), vec![vip]);

        // Removing the exclusion re-enables the territorial rule.
        set_assignment_exclusion(&mut db, org_id, false, None).unwrap();
        assert_eq!(process_assignment_pending(&mut db, 10).unwrap(), 1);
        let (_, mid, source, _) = state(&db, m).unwrap();
        assert_eq!((mid, source.as_str()), (Some(a.id), "territory"));
        assert!(label_ids(&db, m).contains(&label_id(&db, "Ответственный: Анна")));
        assert!(label_ids(&db, m).contains(&vip));
    }

    #[test]
    fn explicit_org_rule_beats_territory_and_inactive_manager_falls_through() {
        let mut db = memory();
        let a = manager(&db, "Анна");
        let b = manager(&db, "Борис");
        let org_id = org(&mut db, "7707083893", Some("Москва"), Some("Москва"), None);
        let territory = rule(&mut db, RuleInput { name: "Москва".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: a.id, ..Default::default() });
        let org_rule = rule(&mut db, RuleInput { name: "Явное".into(), kind: "organization".into(), organization_id: Some(org_id), manager_id: b.id, ..Default::default() });
        let m = mail(&db, 1, "INBOX");
        link(&db, m, org_id);
        process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(state(&db, m).unwrap().2, "organization");
        assert_eq!(state(&db, m).unwrap().1, Some(b.id));

        // Deactivating the explicit rule's manager makes the rule inapplicable; territory applies instead.
        save_manager(&db, ManagerInput { id: Some(b.id), name: b.name.clone(), active: Some(false), ..Default::default() }).unwrap();
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [m]).unwrap();
        process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(state(&db, m).unwrap().2, "territory");
        assert_eq!(state(&db, m).unwrap().1, Some(a.id));
        assert!(!label_ids(&db, m).contains(&label_id(&db, "Ответственный: Борис")));
        assert!(label_ids(&db, m).contains(&label_id(&db, "Ответственный: Анна")));

        // Disabling the explicit rule also falls back to territory.
        save_manager(&db, ManagerInput { id: Some(b.id), name: b.name.clone(), active: Some(true), ..Default::default() }).unwrap();
        rule(&mut db, RuleInput { id: Some(org_rule.id), name: "Явное".into(), kind: "organization".into(), organization_id: Some(org_id), manager_id: b.id, enabled: Some(false), ..Default::default() });
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [m]).unwrap();
        process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(state(&db, m).unwrap().2, "territory");
        assert_eq!(territory.kind, "territory");
    }

    #[test]
    fn territory_requires_known_region_and_all_conditions_and_respects_priority() {
        let mut db = memory();
        let a = manager(&db, "Анна");
        let b = manager(&db, "Борис");
        let unknown = org(&mut db, &inn("770708389"), None, None, None);
        let wrong_city = org(&mut db, &inn("773605000"), Some("Москва"), Some("Казань"), None);
        let matching = org(&mut db, &inn("770708380"), Some("Москва"), Some("Москва"), Some("ЦФО"));
        let m_unknown = mail(&db, 1, "INBOX");
        let m_wrong = mail(&db, 2, "INBOX");
        let m_match = mail(&db, 3, "INBOX");
        link(&db, m_unknown, unknown);
        link(&db, m_wrong, wrong_city);
        link(&db, m_match, matching);
        rule(&mut db, RuleInput { name: "Москва-город".into(), kind: "territory".into(), region: Some("Москва".into()), city: Some("Москва".into()), manager_id: a.id, priority: Some(10), ..Default::default() });
        rule(&mut db, RuleInput { name: "ЦФО".into(), kind: "territory".into(), federal_district: Some("ЦФО".into()), manager_id: b.id, priority: Some(100), ..Default::default() });
        process_assignment_pending(&mut db, 10).unwrap();
        assert!(state(&db, m_unknown).is_none(), "unknown region must not be auto-assigned");
        assert!(state(&db, m_wrong).is_none(), "all populated territory conditions must match");
        let (_, mid, source, _) = state(&db, m_match).unwrap();
        assert_eq!((mid, source.as_str()), (Some(a.id), "territory"), "lower priority number wins");

        // Case/whitespace-insensitive matching and inactive manager skipping.
        let org2 = org(&mut db, &inn("770708391"), Some("  москва "), Some("МОСКВА"), None);
        let m2 = mail(&db, 4, "INBOX");
        link(&db, m2, org2);
        process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(state(&db, m2).unwrap().1, Some(a.id));
        save_manager(&db, ManagerInput { id: Some(a.id), name: a.name.clone(), active: Some(false), ..Default::default() }).unwrap();
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [m2]).unwrap();
        process_assignment_pending(&mut db, 10).unwrap();
        assert!(state(&db, m2).is_none());
    }

    #[test]
    fn auto_move_is_baseline_protected_repeat_safe_and_rejects_forbidden_targets() {
        let mut db = memory();
        let a = manager(&db, "Анна");
        let org_id = org(&mut db, "7707083893", Some("Москва"), Some("Москва"), None);
        let old_mail = mail(&db, 1, "INBOX");
        // Rule is enabled after the old archive exists: baseline protects every older message.
        let saved = rule(&mut db, RuleInput {
            name: "Москва".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: a.id,
            auto_move: Some(true), target_folder: Some("Clients/Moscow".into()), ..Default::default()
        });
        assert!(saved.auto_move);
        assert_eq!(saved.auto_move_baseline_id, old_mail);
        let new_mail = mail(&db, 2, "INBOX");
        let already_there = mail(&db, 3, "Clients/Moscow");
        for m in [old_mail, new_mail, already_there] { link(&db, m, org_id); }
        process_assignment_pending(&mut db, 10).unwrap();

        // Old archive message receives the label/state but is never moved.
        assert_eq!(state(&db, old_mail).unwrap().2, "territory");
        let old_folder: String = db.query_row("SELECT local_folder FROM local_mail WHERE id=?1", [old_mail], |r| r.get(0)).unwrap();
        assert_eq!(old_folder, "INBOX");
        assert_eq!(db.query_row("SELECT count(*) FROM move_jobs WHERE mail_id=?1", [old_mail], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // New message is queued through the local-first move queue exactly once.
        let new_folder: String = db.query_row("SELECT local_folder FROM local_mail WHERE id=?1", [new_mail], |r| r.get(0)).unwrap();
        assert_eq!(new_folder, "Clients/Moscow");
        assert_eq!(db.query_row("SELECT count(*) FROM move_jobs WHERE mail_id=?1 AND target='Clients/Moscow'", [new_mail], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(db.query_row("SELECT moved_folder FROM crm_assignment_state WHERE local_mail_id=?1", [new_mail], |r| r.get::<_, Option<String>>(0)).unwrap().as_deref(), Some("Clients/Moscow"));

        // Message already in the target folder is not moved or queued.
        assert_eq!(db.query_row("SELECT count(*) FROM move_jobs WHERE mail_id=?1", [already_there], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // Re-running the same pending work is idempotent: no duplicate labels or move jobs.
        db.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) VALUES(?1)", [new_mail]).unwrap();
        process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM move_jobs WHERE mail_id=?1", [new_mail], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(label_ids(&db, new_mail).iter().filter(|id| **id == label_id(&db, "Ответственный: Анна")).count(), 1);

        // Forbidden destinations are rejected both at save and at execution time.
        for bad in ["Trash", "Archive", "Deleted Items", "Корзина", "Archive/2024", "", "bad\ntarget"] {
            let err = save_rule(&mut db, RuleInput {
                name: "Bad".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: a.id,
                auto_move: Some(true), target_folder: Some(bad.into()), ..Default::default()
            });
            assert!(err.is_err(), "target {bad:?} must be rejected");
        }
        // A rule stored before target validation (simulated) must also never enqueue a forbidden move.
        db.execute("UPDATE crm_assignment_rules SET target_folder='Trash' WHERE id=?1", [saved.id]).unwrap();
        let m4 = mail(&db, 4, "INBOX");
        link(&db, m4, org_id);
        process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM move_jobs WHERE mail_id=?1", [m4], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // Preview reports old and new messages separately and never moves anything.
        db.execute("UPDATE crm_assignment_rules SET target_folder='Clients/Moscow' WHERE id=?1", [saved.id]).unwrap();
        let preview = preview_for_rule(&db, &list_rules(&db).unwrap().into_iter().find(|r| r.id == saved.id).unwrap()).unwrap();
        assert_eq!(preview.0.len(), 1);
        assert_eq!(preview.1, 4);
        assert_eq!(preview.2, 3);
        assert_eq!(preview.3, 3);
    }

    #[test]
    fn deleting_rule_requeues_messages_and_clears_automatic_labels() {
        let mut db = memory();
        let a = manager(&db, "Анна");
        let org_id = org(&mut db, "7707083893", Some("Москва"), None, None);
        let r = rule(&mut db, RuleInput { name: "Москва".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: a.id, ..Default::default() });
        let m = mail(&db, 1, "INBOX");
        link(&db, m, org_id);
        db.execute("INSERT INTO labels(name,color) VALUES('Клиент','#00ff00')", []).unwrap();
        let user_label = label_id(&db, "Клиент");
        db.execute("INSERT INTO mail_labels(mail_id,label_id) VALUES(?1,?2)", params![m, user_label]).unwrap();
        process_assignment_pending(&mut db, 10).unwrap();
        assert_eq!(state(&db, m).unwrap().2, "territory");
        assert!(label_ids(&db, m).contains(&label_id(&db, "Ответственный: Анна")));

        delete_rule(&mut db, r.id).unwrap();
        assert!(list_rules(&db).unwrap().iter().all(|rule| rule.id != r.id));
        assert_eq!(process_assignment_pending(&mut db, 10).unwrap(), 0);
        assert!(state(&db, m).is_none());
        assert_eq!(label_ids(&db, m), vec![user_label]);
        // Deleting a missing rule is a no-op.
        delete_rule(&mut db, 9999).unwrap();
    }

    #[test]
    fn manager_and_rule_validation() {
        let mut db = memory();
        assert!(save_manager(&db, ManagerInput { name: "  ".into(), ..Default::default() }).is_err());
        assert!(save_manager(&db, ManagerInput { name: "Анна".into(), email: Some("bad".into()), ..Default::default() }).is_err());
        let a = save_manager(&db, ManagerInput { name: "Анна".into(), email: Some("Anna@Example.RU".into()), ..Default::default() }).unwrap();
        assert_eq!(a.email.as_deref(), Some("anna@example.ru"));
        let inactive = save_manager(&db, ManagerInput { name: "Олег".into(), active: Some(false), ..Default::default() }).unwrap();
        let org_id = org(&mut db, "7707083893", Some("Москва"), None, None);

        let base = RuleInput { name: "Правило".into(), kind: "territory".into(), region: Some("Москва".into()), manager_id: a.id, ..Default::default() };
        assert!(save_rule(&mut db, RuleInput { kind: "unknown".into(), ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { region: None, ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { organization_id: Some(org_id), ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { manager_id: inactive.id, ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { kind: "organization".into(), organization_id: None, region: None, ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { kind: "organization".into(), organization_id: Some(org_id), region: Some("Москва".into()), ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { auto_move: Some(true), target_folder: None, ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { auto_move: Some(true), target_folder: Some("Trash".into()), ..base.clone() }).is_err());
        assert!(save_rule(&mut db, RuleInput { id: Some(999), ..base.clone() }).is_err());
        let saved = save_rule(&mut db, base.clone()).unwrap();
        assert!(!saved.auto_move, "auto-move must be off by default");
        let managers = list_managers(&db).unwrap();
        assert!(managers.iter().any(|m| m.id == a.id));
        assert!(managers.iter().any(|m| m.id == inactive.id));
        for group in ["Шевченко", "Лиля и Света", "Олеся", "Общие"] {
            assert!(managers.iter().any(|m| m.name == group && m.active), "seed group {group}");
        }
        let rules = list_rules(&db).unwrap();
        assert!(rules.iter().any(|r| r.id == saved.id));
        // Seeded regional rules must not borrow the region from an explicitly invalid duplicate test input.
        assert_eq!(rules.iter().filter(|r| r.region.as_deref() == Some("Москва")).count(), 1);
        assert_eq!(rules.len(), 1 + 22 + 23 + 13 + 25);
    }
}
