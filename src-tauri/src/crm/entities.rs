//! Stage 4 CRM entities: organizations, contacts, notes, lists, client card and history.
use crate::*;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;

fn err(e: impl ToString) -> String {
    e.to_string()
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn clean_any(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_string())
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct OrganizationInput {
    pub inn: String,
    pub name: Option<String>,
    pub short_name: Option<String>,
    pub kpp: Option<String>,
    pub ogrn: Option<String>,
    pub legal_address: Option<String>,
    pub actual_address: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub federal_district: Option<String>,
    pub website: Option<String>,
    pub service_region: Option<String>,
    pub notes: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub manager_id: Option<Option<i64>>,
    pub phones: Option<Vec<String>>,
    pub emails: Option<Vec<String>>,
    pub domains: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CrmPhone {
    pub id: i64,
    pub phone: String,
    pub normalized: String,
    pub ext: Option<String>,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagerDto {
    pub id: i64,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub note: String,
    pub active: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BranchDto {
    pub id: i64,
    pub organization_id: i64,
    pub kpp: Option<String>,
    pub name: Option<String>,
    pub address: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NoteDto {
    pub id: i64,
    pub entity_type: String,
    pub entity_id: i64,
    pub body: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrgRef {
    pub id: i64,
    pub inn: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContactSummary {
    pub id: i64,
    pub email: String,
    pub name: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub middle_name: Option<String>,
    pub position: Option<String>,
    pub phone: Option<String>,
    pub organization_name: Option<String>,
    pub last_interaction_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContactEmailDto {
    pub email: String,
    pub is_primary: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContactDetail {
    pub id: i64,
    pub email: String,
    pub name: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub middle_name: Option<String>,
    pub position: Option<String>,
    pub department: Option<String>,
    pub notes: Option<String>,
    pub source: String,
    pub data_updated_at: Option<i64>,
    pub last_interaction_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived_at: Option<i64>,
    pub emails: Vec<ContactEmailDto>,
    pub phones: Vec<CrmPhone>,
    pub organizations: Vec<OrgRef>,
    pub note_items: Vec<NoteDto>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationDetail {
    pub id: i64,
    pub inn: String,
    pub kpp: Option<String>,
    pub ogrn: Option<String>,
    pub name: Option<String>,
    pub short_name: Option<String>,
    pub legal_address: Option<String>,
    pub actual_address: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub federal_district: Option<String>,
    pub website: Option<String>,
    pub service_region: Option<String>,
    pub notes: Option<String>,
    pub source: String,
    pub data_updated_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived_at: Option<i64>,
    pub excluded_from_assignment: bool,
    pub manager: Option<ManagerDto>,
    pub phones: Vec<CrmPhone>,
    pub emails: Vec<String>,
    pub domains: Vec<String>,
    pub branches: Vec<BranchDto>,
    pub contacts: Vec<ContactSummary>,
    pub note_items: Vec<NoteDto>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrgSummary {
    pub id: i64,
    pub inn: String,
    pub kpp: Option<String>,
    pub ogrn: Option<String>,
    pub name: Option<String>,
    pub short_name: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub manager_name: Option<String>,
    pub contacts_count: i64,
    pub messages_count: i64,
    pub last_mail_at: Option<i64>,
    pub notes_count: i64,
    pub updated_at: i64,
    pub archived_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrgListPage {
    pub items: Vec<OrgSummary>,
    pub total: i64,
    pub next_offset: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContactListPage {
    pub items: Vec<ContactSummary>,
    pub total: i64,
    pub next_offset: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContactListFilter {
    pub query: Option<String>,
    pub organization_id: Option<i64>,
    pub sort: Option<String>,
    pub offset: Option<u32>,
    pub limit: Option<u32>,
    pub archived: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrgListFilter {
    pub query: Option<String>,
    pub sort: Option<String>,
    pub offset: Option<u32>,
    pub limit: Option<u32>,
    pub archived: Option<bool>,
    pub manager_group: Option<String>,
    pub incomplete: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ContactInput {
    pub emails: Option<Vec<String>>,
    pub phones: Option<Vec<String>>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub middle_name: Option<String>,
    pub name: Option<String>,
    pub position: Option<String>,
    pub department: Option<String>,
    pub notes: Option<String>,
    pub organization_ids: Option<Vec<i64>>,
}

fn load_manager(db: &Connection, id: i64) -> Result<Option<ManagerDto>, String> {
    db.query_row(
        "SELECT id,name,email,phone,note,active FROM crm_managers WHERE id=?1",
        [id],
        |r| {
            Ok(ManagerDto {
                id: r.get(0)?,
                name: r.get(1)?,
                email: r.get(2)?,
                phone: r.get(3)?,
                note: r.get(4)?,
                active: r.get::<_, i64>(5)? != 0,
            })
        },
    )
    .optional()
    .map_err(err)
}

fn phone_list(db: &Connection, table: &str, column: &str, id: i64) -> Result<Vec<CrmPhone>, String> {
    let sql = format!(
        "SELECT id,phone,normalized,ext,label FROM {table} WHERE {column}=?1 ORDER BY id"
    );
    let mut stmt = db.prepare(&sql).map_err(err)?;
    let rows = stmt
        .query_map([id], |r| {
            Ok(CrmPhone {
                id: r.get(0)?,
                phone: r.get(1)?,
                normalized: r.get(2)?,
                ext: r.get(3)?,
                label: r.get(4)?,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn org_emails(db: &Connection, id: i64) -> Result<Vec<String>, String> {
    let mut stmt = db
        .prepare("SELECT email FROM crm_organization_emails WHERE organization_id=?1 ORDER BY id")
        .map_err(err)?;
    let rows = stmt.query_map([id], |r| r.get(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn org_domains(db: &Connection, id: i64) -> Result<Vec<String>, String> {
    let mut stmt = db
        .prepare("SELECT domain FROM crm_organization_domains WHERE organization_id=?1 ORDER BY id")
        .map_err(err)?;
    let rows = stmt.query_map([id], |r| r.get(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn org_branches(db: &Connection, id: i64) -> Result<Vec<BranchDto>, String> {
    let mut stmt = db
        .prepare("SELECT id,organization_id,kpp,name,address,region,city,source FROM crm_organization_branches WHERE organization_id=?1 ORDER BY id")
        .map_err(err)?;
    let rows = stmt
        .query_map([id], |r| {
            Ok(BranchDto {
                id: r.get(0)?,
                organization_id: r.get(1)?,
                kpp: r.get(2)?,
                name: r.get(3)?,
                address: r.get(4)?,
                region: r.get(5)?,
                city: r.get(6)?,
                source: r.get(7)?,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

pub(crate) fn notes_for(db: &Connection, entity_type: &str, id: i64) -> Result<Vec<NoteDto>, String> {
    let mut stmt = db
        .prepare("SELECT id,entity_type,entity_id,body,created_at,updated_at FROM crm_notes WHERE entity_type=?1 AND entity_id=?2 ORDER BY updated_at DESC,id DESC")
        .map_err(err)?;
    let rows = stmt
        .query_map(params![entity_type, id], |r| {
            Ok(NoteDto {
                id: r.get(0)?,
                entity_type: r.get(1)?,
                entity_id: r.get(2)?,
                body: r.get(3)?,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn org_contacts(db: &Connection, id: i64) -> Result<Vec<ContactSummary>, String> {
    let mut stmt = db
        .prepare(
            "SELECT c.id,c.email,c.name,c.first_name,c.last_name,c.middle_name,c.position,c.phone,c.last_interaction_at,c.updated_at
             FROM crm_verified_contact_links oc JOIN contacts c ON c.id=oc.contact_id
             WHERE oc.organization_id=?1 AND c.archived_at IS NULL AND c.merged_into_id IS NULL
             ORDER BY barabachka_lower(coalesce(c.last_name,c.name,c.email,'')),c.id",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map([id], |r| contact_summary_from_row(r))
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

fn contact_summary_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ContactSummary> {
    Ok(ContactSummary {
        id: r.get(0)?,
        email: r.get(1)?,
        name: r.get(2)?,
        first_name: r.get(3)?,
        last_name: r.get(4)?,
        middle_name: r.get(5)?,
        position: r.get(6)?,
        phone: r.get(7)?,
        organization_name: None,
        last_interaction_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

pub(crate) fn organization_detail(db: &Connection, id: i64) -> Result<OrganizationDetail, String> {
    let mut detail = db
        .query_row(
            "SELECT id,inn,kpp,ogrn,name,short_name,legal_address,actual_address,region,city,federal_district,website,service_region,notes,source,data_updated_at,created_at,updated_at,archived_at,manager_id
             FROM organizations WHERE id=?1",
            [id],
            |r| {
                Ok(OrganizationDetail {
                    id: r.get(0)?,
                    inn: r.get(1)?,
                    kpp: r.get(2)?,
                    ogrn: r.get(3)?,
                    name: r.get(4)?,
                    short_name: r.get(5)?,
                    legal_address: r.get(6)?,
                    actual_address: r.get(7)?,
                    region: r.get(8)?,
                    city: r.get(9)?,
                    federal_district: r.get(10)?,
                    website: r.get(11)?,
                    service_region: r.get(12)?,
                    notes: r.get(13)?,
                    source: r.get(14)?,
                    data_updated_at: r.get(15)?,
                    created_at: r.get(16)?,
                    updated_at: r.get(17)?,
                    archived_at: r.get(18)?,
                    excluded_from_assignment: false,
                    manager: None,
                    phones: Vec::new(),
                    emails: Vec::new(),
                    domains: Vec::new(),
                    branches: Vec::new(),
                    contacts: Vec::new(),
                    note_items: Vec::new(),
                })
            },
        )
        .optional()
        .map_err(err)?
        .ok_or_else(|| "Организация не найдена".to_string())?;
    let manager_id: Option<i64> = db
        .query_row("SELECT manager_id FROM organizations WHERE id=?1", [id], |r| r.get(0))
        .optional()
        .map_err(err)?
        .flatten();
    if let Some(mid) = manager_id {
        detail.manager = load_manager(db, mid)?;
    }
    detail.phones = phone_list(db, "crm_organization_phones", "organization_id", id)?;
    detail.emails = org_emails(db, id)?;
    detail.domains = org_domains(db, id)?;
    detail.branches = org_branches(db, id)?;
    detail.contacts = org_contacts(db, id)?;
    detail.note_items = notes_for(db, "organization", id)?;
    detail.excluded_from_assignment = db
        .query_row("SELECT EXISTS(SELECT 1 FROM crm_assignment_exclusions WHERE organization_id=?1)", [id], |r| r.get::<_, bool>(0))
        .unwrap_or(false);
    Ok(detail)
}

pub(crate) fn contact_detail(db: &Connection, id: i64) -> Result<ContactDetail, String> {
    let mut detail = db
        .query_row(
            "SELECT id,email,name,first_name,last_name,middle_name,position,department,notes,source,data_updated_at,last_interaction_at,created_at,updated_at,archived_at FROM contacts WHERE id=?1",
            [id],
            |r| {
                Ok(ContactDetail {
                    id: r.get(0)?,
                    email: r.get(1)?,
                    name: r.get(2)?,
                    first_name: r.get(3)?,
                    last_name: r.get(4)?,
                    middle_name: r.get(5)?,
                    position: r.get(6)?,
                    department: r.get(7)?,
                    notes: r.get(8)?,
                    source: r.get(9)?,
                    data_updated_at: r.get(10)?,
                    last_interaction_at: r.get(11)?,
                    created_at: r.get(12)?,
                    updated_at: r.get(13)?,
                    archived_at: r.get(14)?,
                    emails: Vec::new(),
                    phones: Vec::new(),
                    organizations: Vec::new(),
                    note_items: Vec::new(),
                })
            },
        )
        .optional()
        .map_err(err)?
        .ok_or_else(|| "Контакт не найден".to_string())?;
    {
        let mut stmt = db
            .prepare("SELECT email,is_primary FROM crm_contact_emails WHERE contact_id=?1 ORDER BY is_primary DESC,id")
            .map_err(err)?;
        let rows = stmt
            .query_map([id], |r| {
                Ok(ContactEmailDto {
                    email: r.get(0)?,
                    is_primary: r.get::<_, i64>(1)? != 0,
                })
            })
            .map_err(err)?;
        detail.emails = rows.collect::<Result<Vec<_>, _>>().map_err(err)?;
    }
    detail.phones = phone_list(db, "crm_contact_phones", "contact_id", id)?;
    {
        let mut stmt = db
            .prepare("SELECT o.id,o.inn,o.name FROM organization_contacts oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=?1 ORDER BY o.id")
            .map_err(err)?;
        let rows = stmt
            .query_map([id], |r| {
                Ok(OrgRef {
                    id: r.get(0)?,
                    inn: r.get(1)?,
                    name: r.get(2)?,
                })
            })
            .map_err(err)?;
        detail.organizations = rows.collect::<Result<Vec<_>, _>>().map_err(err)?;
    }
    detail.note_items = notes_for(db, "contact", id)?;
    Ok(detail)
}

pub(crate) fn org_list(db: &Connection, filter: &OrgListFilter) -> Result<OrgListPage, String> {
    let query = filter.query.as_deref().unwrap_or("").trim().to_lowercase();
    let digits: String = filter
        .query
        .as_deref()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let phone = if digits.len() >= 5 {
        crate::crm::normalize_phone(&digits)
    } else {
        String::new()
    };
    let archived = if filter.archived.unwrap_or(false) { 1 } else { 0 };
    let manager_group = filter.manager_group.as_deref().unwrap_or("").trim().to_lowercase();
    let incomplete=filter.incomplete.unwrap_or(false);
    let where_sql = "o.merged_into_id IS NULL AND (o.archived_at IS NOT NULL)=?1
        AND (NOT ?6 OR coalesce(nullif(trim(o.short_name),''),nullif(trim(o.name),'')) IS NULL OR nullif(trim(o.region),'') IS NULL OR o.manager_id IS NULL)
        AND (?5='' OR (?5='none' AND o.manager_id IS NULL)
          OR EXISTS(SELECT 1 FROM crm_managers m WHERE m.id=o.manager_id AND barabachka_lower(trim(m.name))=?5))
        AND (?2='' OR instr(barabachka_lower(coalesce(o.name,'')),?2)>0
          OR instr(barabachka_lower(coalesce(o.short_name,'')),?2)>0
          OR (?3<>'' AND (instr(o.inn,?3)>0 OR instr(coalesce(o.kpp,''),?3)>0 OR instr(coalesce(o.ogrn,''),?3)>0))
          OR instr(barabachka_lower(coalesce(o.city,'')),?2)>0 OR instr(barabachka_lower(coalesce(o.region,'')),?2)>0
          OR EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=o.id AND instr(d.domain,?2)>0)
          OR EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND instr(e.normalized,?2)>0)
          OR EXISTS(SELECT 1 FROM crm_organization_phones p WHERE p.organization_id=o.id AND (?4<>'' AND instr(p.normalized,?4)>0))
          OR EXISTS(SELECT 1 FROM crm_verified_contact_links oc JOIN crm_contact_emails ce ON ce.contact_id=oc.contact_id WHERE oc.organization_id=o.id AND instr(ce.normalized,?2)>0)
          OR EXISTS(SELECT 1 FROM crm_verified_contact_links oc JOIN crm_contact_phones cp ON cp.contact_id=oc.contact_id WHERE oc.organization_id=o.id AND (?4<>'' AND instr(cp.normalized,?4)>0)))";
    let total: i64 = db
        .query_row(
            &format!("SELECT count(*) FROM organizations o WHERE {where_sql}"),
            params![archived, query, digits, phone, manager_group,incomplete],
            |r| r.get(0),
        )
        .map_err(err)?;
    let order = match filter.sort.as_deref().unwrap_or("name") {
        "updated" => "o.updated_at DESC,o.id DESC",
        "created" => "o.created_at DESC,o.id DESC",
        "inn" => "o.inn ASC,o.id ASC",
        "city" => "barabachka_lower(coalesce(o.city,'')) ASC,barabachka_lower(coalesce(o.name,'')) ASC",
        "activity" => "(last_mail_at IS NULL),last_mail_at DESC,o.id DESC",
        "messages" => "messages_count DESC,o.id DESC",
        "contacts" => "contacts_count DESC,o.id DESC",
        "region" => "(nullif(trim(o.region),'') IS NULL),barabachka_lower(coalesce(o.region,'')),barabachka_lower(coalesce(o.city,'')),o.id ASC",
        _ => "(coalesce(nullif(trim(o.short_name),''),nullif(trim(o.name),'')) IS NULL),barabachka_lower(coalesce(nullif(trim(o.short_name),''),nullif(trim(o.name),''),o.inn,'')) ASC,o.id ASC",
    };
    let limit = filter.limit.unwrap_or(50).clamp(1, 200) as i64;
    let offset = filter.offset.unwrap_or(0) as i64;
    let sql = format!(
        "SELECT o.id,o.inn,o.kpp,o.ogrn,o.name,o.short_name,o.city,o.region,
                (SELECT m.name FROM crm_managers m WHERE m.id=o.manager_id),
                (SELECT count(*) FROM crm_verified_contact_links oc JOIN contacts c ON c.id=oc.contact_id WHERE oc.organization_id=o.id AND c.archived_at IS NULL AND c.merged_into_id IS NULL) AS contacts_count,
                (SELECT count(*) FROM (
                    SELECT lo.local_id AS id FROM crm_verified_mail_links lo WHERE lo.organization_id=o.id
                    UNION
                    SELECT l.id FROM crm_verified_message_links om JOIN mail_locations ml ON ml.message_id=om.message_id
                    JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid
                    WHERE om.organization_id=o.id
                ) linked JOIN local_headers lh ON lh.id=linked.id) AS messages_count,
                (SELECT max(lh.date_utc) FROM (
                    SELECT lo.local_id AS id FROM crm_verified_mail_links lo WHERE lo.organization_id=o.id
                    UNION
                    SELECT l.id FROM crm_verified_message_links om JOIN mail_locations ml ON ml.message_id=om.message_id
                    JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid
                    WHERE om.organization_id=o.id
                ) linked JOIN local_headers lh ON lh.id=linked.id) AS last_mail_at,
                (SELECT count(*) FROM crm_notes n WHERE n.entity_type='organization' AND n.entity_id=o.id) AS notes_count,
                o.updated_at,o.archived_at
         FROM organizations o
         WHERE {where_sql}
         ORDER BY {order} LIMIT ?7 OFFSET ?8"
    );
    let mut stmt = db.prepare(&sql).map_err(err)?;
    let rows = stmt
        .query_map(params![archived, query, digits, phone, manager_group,incomplete, limit, offset], |r| {
            Ok(OrgSummary {
                id: r.get(0)?,
                inn: r.get(1)?,
                kpp: r.get(2)?,
                ogrn: r.get(3)?,
                name: r.get(4)?,
                short_name: r.get(5)?,
                city: r.get(6)?,
                region: r.get(7)?,
                manager_name: r.get(8)?,
                contacts_count: r.get(9)?,
                messages_count: r.get(10)?,
                last_mail_at: r.get(11)?,
                notes_count: r.get(12)?,
                updated_at: r.get(13)?,
                archived_at: r.get(14)?,
            })
        })
        .map_err(err)?;
    let items = rows.collect::<Result<Vec<_>, _>>().map_err(err)?;
    let next_offset = if offset + items.len() as i64 >= total {
        None
    } else {
        Some((offset + items.len() as i64) as u32)
    };
    Ok(OrgListPage {
        items,
        total,
        next_offset,
    })
}

pub(crate) fn contact_list(db: &Connection, filter: &ContactListFilter) -> Result<ContactListPage, String> {
    let query = filter.query.as_deref().unwrap_or("").trim().to_lowercase();
    let digits: String = filter
        .query
        .as_deref()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let phone = if digits.len() >= 5 {
        crate::crm::normalize_phone(&digits)
    } else {
        String::new()
    };
    let archived = if filter.archived.unwrap_or(false) { 1 } else { 0 };
    let org_filter = filter.organization_id.unwrap_or(0);
    let where_sql = "c.merged_into_id IS NULL AND (c.archived_at IS NOT NULL)=?1
        AND (?5=0 OR EXISTS(SELECT 1 FROM crm_verified_contact_links oc WHERE oc.contact_id=c.id AND oc.organization_id=?5))
        AND (?2='' OR instr(barabachka_lower(coalesce(c.last_name,'')),?2)>0
          OR instr(barabachka_lower(coalesce(c.first_name,'')),?2)>0
          OR instr(barabachka_lower(coalesce(c.middle_name,'')),?2)>0
          OR instr(barabachka_lower(coalesce(c.name,'')),?2)>0
          OR instr(barabachka_lower(coalesce(c.position,'')),?2)>0
          OR instr(lower(trim(c.email)),?2)>0
          OR EXISTS(SELECT 1 FROM crm_contact_emails ce WHERE ce.contact_id=c.id AND instr(ce.normalized,?2)>0)
          OR EXISTS(SELECT 1 FROM crm_contact_phones cp WHERE cp.contact_id=c.id AND (?4<>'' AND instr(cp.normalized,?4)>0))
          OR EXISTS(SELECT 1 FROM crm_verified_contact_links oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=c.id AND (instr(barabachka_lower(coalesce(o.name,'')),?2)>0 OR (?3<>'' AND instr(o.inn,?3)>0))))";
    let total: i64 = db
        .query_row(
            &format!("SELECT count(*) FROM contacts c WHERE {where_sql}"),
            params![archived, query, digits, phone, org_filter],
            |r| r.get(0),
        )
        .map_err(err)?;
    let order = match filter.sort.as_deref().unwrap_or("name") {
        "updated" => "c.updated_at DESC,c.id DESC",
        "created" => "c.created_at DESC,c.id DESC",
        "interaction" => "coalesce(c.last_interaction_at,0) DESC,c.id DESC",
        "email" => "lower(trim(c.email)) ASC,c.id ASC",
        _ => "barabachka_lower(coalesce(c.last_name,c.name,c.email,'')) ASC,barabachka_lower(coalesce(c.first_name,'')) ASC,c.id ASC",
    };
    let limit = filter.limit.unwrap_or(50).clamp(1, 200) as i64;
    let offset = filter.offset.unwrap_or(0) as i64;
    let sql = format!(
        "SELECT c.id,c.email,c.name,c.first_name,c.last_name,c.middle_name,c.position,c.phone,
                (SELECT o.name FROM crm_verified_contact_links oc JOIN organizations o ON o.id=oc.organization_id WHERE oc.contact_id=c.id ORDER BY (o.name IS NULL),o.id LIMIT 1),
                c.last_interaction_at,c.updated_at
         FROM contacts c WHERE {where_sql} ORDER BY {order} LIMIT ?6 OFFSET ?7"
    );
    let mut stmt = db.prepare(&sql).map_err(err)?;
    let rows = stmt
        .query_map(params![archived, query, digits, phone, org_filter, limit, offset], |r| {
            Ok(ContactSummary {
                id: r.get(0)?,
                email: r.get(1)?,
                name: r.get(2)?,
                first_name: r.get(3)?,
                last_name: r.get(4)?,
                middle_name: r.get(5)?,
                position: r.get(6)?,
                phone: r.get(7)?,
                organization_name: r.get(8)?,
                last_interaction_at: r.get(9)?,
                updated_at: r.get(10)?,
            })
        })
        .map_err(err)?;
    let items = rows.collect::<Result<Vec<_>, _>>().map_err(err)?;
    let next_offset = if offset + items.len() as i64 >= total {
        None
    } else {
        Some((offset + items.len() as i64) as u32)
    };
    Ok(ContactListPage {
        items,
        total,
        next_offset,
    })
}

fn replace_org_phones(tx: &Connection, org_id: i64, values: &[String]) -> Result<(), String> {
    tx.execute("DELETE FROM crm_organization_phones WHERE organization_id=?1", [org_id])
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    for raw in values {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (phone_part, ext) = crate::crm::parse_ext(raw);
        let normalized = crate::crm::normalize_phone(&phone_part);
        if normalized.is_empty() || !seen.insert((normalized.clone(), ext.clone())) {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO crm_organization_phones(organization_id,phone,normalized,ext,label,source) VALUES(?1,?2,?3,?4,'','manual')",
            params![org_id, raw, normalized, ext],
        )
        .map_err(err)?;
    }
    Ok(())
}

fn replace_org_emails(tx: &Connection, org_id: i64, values: &[String]) -> Result<(), String> {
    tx.execute("DELETE FROM crm_organization_emails WHERE organization_id=?1", [org_id])
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    for raw in values {
        let Some(norm) = crate::crm::normalize_email(raw) else { continue };
        if !seen.insert(norm.clone()) {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO crm_organization_emails(organization_id,email,normalized,source) VALUES(?1,?2,?3,'manual')",
            params![org_id, norm, norm],
        )
        .map_err(err)?;
    }
    Ok(())
}

fn replace_org_domains(tx: &Connection, org_id: i64, values: &[String]) -> Result<(), String> {
    tx.execute("DELETE FROM crm_organization_domains WHERE organization_id=?1", [org_id])
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    for raw in values {
        let Some(domain) = crate::crm::normalize_org_domain(raw) else { continue };
        if !seen.insert(domain.clone()) {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO crm_organization_domains(organization_id,domain,source) VALUES(?1,?2,'manual')",
            params![org_id, domain],
        )
        .map_err(err)?;
    }
    Ok(())
}

fn derive_domains(website: Option<&str>, domains: &[String]) -> Vec<String> {
    let mut out: Vec<String> = domains.to_vec();
    if let Some(site) = website {
        if let Some(domain) = crate::crm::normalize_org_domain(site) {
            if !out.iter().any(|d| d.eq_ignore_ascii_case(&domain)) {
                out.push(domain);
            }
        }
    }
    out
}

fn validate_org_fields(inn: &str, kpp: &Option<String>, ogrn: &Option<String>) -> Result<(), String> {
    if !crate::inn::is_valid_inn(inn) {
        return Err("Некорректный ИНН (нужны 10 или 12 цифр с верной контрольной суммой)".into());
    }
    if let Some(kpp) = kpp {
        if !kpp.is_empty() && !crate::crm::is_valid_kpp(kpp) {
            return Err("Некорректный КПП (9 цифр)".into());
        }
    }
    if let Some(ogrn) = ogrn {
        if !ogrn.is_empty() && !crate::crm::is_valid_ogrn(ogrn) {
            return Err("Некорректный ОГРН/ОГРНИП".into());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn record_sources(
    tx: &Connection,
    entity_type: &str,
    id: i64,
    source: &str,
    fields: &[&str],
) -> Result<(), String> {
    for field in fields {
        tx.execute(
            "INSERT INTO crm_field_sources(entity_type,entity_id,field,source,confidence,updated_at) VALUES(?1,?2,?3,?4,1.0,unixepoch())
             ON CONFLICT(entity_type,entity_id,field) DO UPDATE SET source=excluded.source,updated_at=excluded.updated_at",
            params![entity_type, id, field, source],
        )
        .map_err(err)?;
    }
    Ok(())
}

pub(crate) fn save_organization(
    db: &mut Connection,
    id: Option<i64>,
    input: OrganizationInput,
) -> Result<OrganizationDetail, String> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let result = save_organization_tx(&tx, id, input)?;
    tx.commit().map_err(err)?;
    Ok(result)
}

fn save_organization_tx(
    tx: &Connection,
    id: Option<i64>,
    input: OrganizationInput,
) -> Result<OrganizationDetail, String> {
    let existing = match id {
        Some(id) => Some(organization_detail(tx, id)?),
        None => None,
    };
    let inn = {
        let normalized = crate::crm::normalize_req(&input.inn);
        if normalized.is_empty() {
            existing.as_ref().map(|o| o.inn.clone()).unwrap_or_default()
        } else {
            normalized
        }
    };
    let kpp_present = input.kpp.is_some();
    let kpp: Option<String> = match input.kpp.as_deref() {
        Some(v) => {
            let n = crate::crm::normalize_req(v);
            if n.is_empty() { None } else { Some(n) }
        }
        None => existing.as_ref().and_then(|o| o.kpp.clone()),
    };
    let ogrn_present = input.ogrn.is_some();
    let ogrn: Option<String> = match input.ogrn.as_deref() {
        Some(v) => {
            let n = crate::crm::normalize_req(v);
            if n.is_empty() { None } else { Some(n) }
        }
        None => existing.as_ref().and_then(|o| o.ogrn.clone()),
    };
    validate_org_fields(&inn, &kpp, &ogrn)?;
    let region_present = input.region.is_some();
    let region_value: Option<String> = match clean_any(input.region.clone()) {
        Some(v) if !v.is_empty() => Some(crate::crm::normalize_region(&v).unwrap_or(v)),
        other => other,
    };
    // One card per INN; other KPPs are branches and are never silently merged.
    let same_inn: Option<(i64, Option<i64>, Option<i64>, Option<String>)> = tx
        .query_row(
            "SELECT id,archived_at,merged_into_id,kpp FROM organizations WHERE inn=?1 AND id<>coalesce(?2,-1) LIMIT 1",
            params![inn, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(err)?;
    if let Some((other, archived_at, merged_into, existing_kpp)) = same_inn {
        if merged_into.is_some() {
            return Err(format!("Организация с ИНН {inn} уже объединена с другой карточкой"));
        }
        if archived_at.is_some() {
            return Err(format!("Организация с ИНН {inn} существует в архиве. Восстановите её из архива."));
        }
        if id.is_some() {
            return Err(format!("Организация с ИНН {inn} уже существует"));
        }
        if kpp.is_some() && kpp != existing_kpp {
            // Creating another card for an existing active INN with a different KPP
            // adds a branch instead of merging or duplicating the organization.
            tx.execute(
                "INSERT INTO crm_organization_branches(organization_id,kpp,name,address,region,city,source) VALUES(?1,?2,?3,?4,?5,?6,'manual')
                 ON CONFLICT DO NOTHING",
                params![
                    other,
                    kpp,
                    clean_opt(input.name.clone()),
                    clean_opt(input.actual_address.clone().or(input.legal_address.clone())),
                    clean_opt(region_value.clone()),
                    clean_opt(input.city.clone())
                ],
            )
            .map_err(err)?;
            return organization_detail(tx, other);
        }
        return Err(format!("Организация с ИНН {inn} уже существует"));
    }
    if let Some(Some(mid)) = input.manager_id {
        if mid > 0 {
            let active: bool = tx
                .query_row("SELECT EXISTS(SELECT 1 FROM crm_managers WHERE id=?1 AND active=1)", [mid], |r| r.get(0))
                .map_err(err)?;
            let unchanged = existing
                .as_ref()
                .and_then(|o| o.manager.as_ref())
                .map(|m| m.id == mid)
                .unwrap_or(false);
            if !active && !unchanged {
                return Err("Ответственный менеджер не найден или неактивен".into());
            }
        }
    }
    // None = field omitted (preserve), Some(None) = explicit null/0 (clear), Some(Some(id)) = assign.
    let manager_id = input.manager_id.map(|v| v.filter(|id| *id > 0));
    let website_present = input.website.is_some();
    let website = clean_opt(input.website.clone());
    let org_id = if let Some(org_id) = id {
        // Preserve omitted fields; explicit empty values clear optional fields.
        tx.execute(
            "UPDATE organizations SET
                inn=?2,
                name=CASE WHEN ?3 IS NULL THEN name ELSE NULLIF(?3,'') END,
                short_name=CASE WHEN ?4 IS NULL THEN short_name ELSE NULLIF(?4,'') END,
                kpp=CASE WHEN ?5 THEN ?6 ELSE kpp END,
                ogrn=CASE WHEN ?7 THEN ?8 ELSE ogrn END,
                legal_address=CASE WHEN ?9 IS NULL THEN legal_address ELSE NULLIF(?9,'') END,
                actual_address=CASE WHEN ?10 IS NULL THEN actual_address ELSE NULLIF(?10,'') END,
                region=CASE WHEN ?11 IS NULL THEN region ELSE NULLIF(?11,'') END,
                city=CASE WHEN ?12 IS NULL THEN city ELSE NULLIF(?12,'') END,
                federal_district=CASE WHEN ?13 IS NULL THEN federal_district ELSE NULLIF(?13,'') END,
                website=CASE WHEN ?14 THEN ?15 ELSE website END,
                service_region=CASE WHEN ?16 IS NULL THEN service_region ELSE NULLIF(?16,'') END,
                notes=CASE WHEN ?17 IS NULL THEN notes ELSE NULLIF(?17,'') END,
                manager_id=CASE WHEN ?18 THEN ?19 ELSE manager_id END,
                source='manual',
                updated_at=unixepoch()
             WHERE id=?1",
            params![
                org_id,
                inn,
                clean_any(input.name.clone()),
                clean_any(input.short_name.clone()),
                kpp_present,
                kpp,
                ogrn_present,
                ogrn,
                clean_any(input.legal_address.clone()),
                clean_any(input.actual_address.clone()),
                region_value.clone(),
                clean_any(input.city.clone()),
                clean_any(input.federal_district.clone()),
                website_present,
                website,
                clean_any(input.service_region.clone()),
                clean_any(input.notes.clone()),
                manager_id.is_some(),
                manager_id.flatten(),
            ],
        )
        .map_err(err)?;
        org_id
    } else {
        let manager_value = manager_id.flatten();
        tx.execute(
            "INSERT INTO organizations(inn,name,short_name,kpp,ogrn,legal_address,actual_address,address,region,city,federal_district,website,service_region,notes,source,manager_id,data_updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8,?9,?10,?11,?12,?13,'manual',?14,unixepoch())",
            params![
                inn,
                clean_opt(input.name.clone()),
                clean_opt(input.short_name.clone()),
                kpp,
                ogrn,
                clean_opt(input.legal_address.clone()),
                clean_opt(input.actual_address.clone()),
                clean_opt(region_value.clone()),
                clean_opt(input.city.clone()),
                clean_opt(input.federal_district.clone()),
                website,
                clean_opt(input.service_region.clone()),
                clean_opt(input.notes.clone()),
                manager_value,
            ],
        )
        .map_err(err)?;
        tx.last_insert_rowid()
    };
    let mut fields: Vec<&str> = vec!["inn"];
    if input.name.is_some() { fields.push("name"); }
    if input.short_name.is_some() { fields.push("short_name"); }
    if input.kpp.is_some() { fields.push("kpp"); }
    if input.ogrn.is_some() { fields.push("ogrn"); }
    if input.legal_address.is_some() { fields.push("legal_address"); }
    if input.actual_address.is_some() { fields.push("actual_address"); }
    if region_present && region_value.is_some() { fields.push("region"); }
    if input.city.is_some() { fields.push("city"); }
    if input.federal_district.is_some() { fields.push("federal_district"); }
    if input.website.is_some() { fields.push("website"); }
    if input.service_region.is_some() { fields.push("service_region"); }
    if input.notes.is_some() { fields.push("notes"); }
    record_sources(tx, "organization", org_id, "manual", &fields)?;
    if region_present && region_value.is_none() {
        tx.execute("DELETE FROM crm_field_sources WHERE entity_type='organization' AND entity_id=?1 AND field='region'", [org_id]).map_err(err)?;
    }
    if input.manager_id.is_some() {
        let value = manager_id.flatten();
        let old_manager = existing.as_ref().and_then(|o| o.manager.as_ref().map(|m| m.id));
        if value != old_manager {
            crate::crm::assignment::set_manager_source(tx, org_id, if value.is_some() { Some("manual") } else { None })?;
        }
    }
    crate::crm::refresh_org_region_and_manager_hints(tx, org_id, None, None, false)?;
    if let Some(phones) = &input.phones {
        replace_org_phones(tx, org_id, phones)?;
    }
    if let Some(emails) = &input.emails {
        replace_org_emails(tx, org_id, emails)?;
    }
    if input.domains.is_some() || input.website.is_some() {
        let domains = match &input.domains {
            Some(list) => derive_domains(website.as_deref(), list),
            None => {
                let mut current = org_domains(tx, org_id)?;
                if website.is_none() {
                    if let Some(old_site) = existing.as_ref().and_then(|o| o.website.as_deref()) {
                        if let Some(old_domain) = crate::crm::normalize_org_domain(old_site) {
                            current.retain(|d| !d.eq_ignore_ascii_case(&old_domain));
                        }
                    }
                }
                derive_domains(website.as_deref(), &current)
            }
        };
        replace_org_domains(tx, org_id, &domains)?;
    }
    organization_detail(tx, org_id)
}

pub(crate) fn archive_organization(db: &Connection, id: i64, archived: bool) -> Result<(), String> {
    let changed = db
        .execute(
            "UPDATE organizations SET archived_at=CASE WHEN ?2 THEN unixepoch() ELSE NULL END,updated_at=unixepoch() WHERE id=?1",
            params![id, archived],
        )
        .map_err(err)?;
    if changed == 0 {
        return Err("Организация не найдена".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct BranchInput {
    pub id: Option<i64>,
    pub organization_id: i64,
    pub kpp: Option<String>,
    pub name: Option<String>,
    pub address: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
}

pub(crate) fn save_branch(db: &Connection, input: BranchInput) -> Result<BranchDto, String> {
    let kpp = clean_opt(input.kpp).map(|v| crate::crm::normalize_req(&v)).filter(|v| !v.is_empty());
    if let Some(k) = &kpp {
        if !crate::crm::is_valid_kpp(k) {
            return Err("Некорректный КПП (9 цифр)".into());
        }
    }
    let exists: bool = db
        .query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1)", [input.organization_id], |r| r.get(0))
        .map_err(err)?;
    if !exists {
        return Err("Организация не найдена".into());
    }
    let id = if let Some(id) = input.id {
        db.execute(
            "UPDATE crm_organization_branches SET kpp=?2,name=?3,address=?4,region=?5,city=?6,updated_at=unixepoch() WHERE id=?1 AND organization_id=?7",
            params![id, kpp, clean_any(input.name), clean_any(input.address), clean_any(input.region), clean_any(input.city), input.organization_id],
        )
        .map_err(err)?;
        id
    } else {
        db.execute(
            "INSERT INTO crm_organization_branches(organization_id,kpp,name,address,region,city,source) VALUES(?1,?2,?3,?4,?5,?6,'manual')",
            params![input.organization_id, kpp, clean_opt(input.name), clean_opt(input.address), clean_opt(input.region), clean_opt(input.city)],
        )
        .map_err(err)?;
        db.last_insert_rowid()
    };
    db.query_row(
        "SELECT id,organization_id,kpp,name,address,region,city,source FROM crm_organization_branches WHERE id=?1",
        [id],
        |r| {
            Ok(BranchDto {
                id: r.get(0)?,
                organization_id: r.get(1)?,
                kpp: r.get(2)?,
                name: r.get(3)?,
                address: r.get(4)?,
                region: r.get(5)?,
                city: r.get(6)?,
                source: r.get(7)?,
            })
        },
    )
    .map_err(err)
}

pub(crate) fn delete_branch(db: &Connection, id: i64) -> Result<(), String> {
    db.execute("DELETE FROM crm_organization_branches WHERE id=?1", [id])
        .map_err(err)?;
    Ok(())
}

fn replace_contact_phones(tx: &Connection, contact_id: i64, values: &[String]) -> Result<Option<String>, String> {
    tx.execute("DELETE FROM crm_contact_phones WHERE contact_id=?1", [contact_id])
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    let mut first: Option<String> = None;
    for raw in values {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (phone_part, ext) = crate::crm::parse_ext(raw);
        let normalized = crate::crm::normalize_phone(&phone_part);
        if normalized.is_empty() || !seen.insert((normalized.clone(), ext.clone())) {
            continue;
        }
        if first.is_none() {
            first = Some(raw.to_string());
        }
        tx.execute(
            "INSERT OR IGNORE INTO crm_contact_phones(contact_id,phone,normalized,ext,label,source) VALUES(?1,?2,?3,?4,'','manual')",
            params![contact_id, raw, normalized, ext],
        )
        .map_err(err)?;
    }
    Ok(first)
}

fn normalize_name_parts(input: &ContactInput, existing: Option<&ContactDetail>) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    let last = match &input.last_name {
        Some(v) => clean_any(Some(v.clone())),
        None => existing.and_then(|c| c.last_name.clone()),
    };
    let first = match &input.first_name {
        Some(v) => clean_any(Some(v.clone())),
        None => existing.and_then(|c| c.first_name.clone()),
    };
    let middle = match &input.middle_name {
        Some(v) => clean_any(Some(v.clone())),
        None => existing.and_then(|c| c.middle_name.clone()),
    };
    let explicit = clean_any(input.name.clone());
    let name = if explicit.is_some() {
        explicit
    } else if input.last_name.is_some() || input.first_name.is_some() || input.middle_name.is_some() {
        let parts: Vec<String> = [last.clone(), first.clone(), middle.clone()]
            .into_iter()
            .flatten()
            .filter(|v| !v.is_empty())
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        }
    } else {
        existing.and_then(|c| c.name.clone())
    };
    (last, first, middle, name)
}

fn validate_email_list(emails: &Option<Vec<String>>, existing: Option<&ContactDetail>) -> Result<Vec<String>, String> {
    let raw_values: Vec<String> = match emails {
        Some(list) => list.clone(),
        None => existing
            .map(|c| c.emails.iter().map(|e| e.email.clone()).collect())
            .unwrap_or_default(),
    };
    let mut list = Vec::new();
    for raw in raw_values {
        let Some(norm) = crate::crm::normalize_email(&raw) else {
            if raw.trim().is_empty() {
                continue;
            }
            return Err(format!("Некорректный email: {raw}"));
        };
        if !list.iter().any(|v: &String| v == &norm) {
            list.push(norm);
        }
    }
    if list.is_empty() {
        return Err("Укажите хотя бы один email контакта".into());
    }
    Ok(list)
}

fn replace_contact_emails(tx: &Connection, contact_id: i64, emails: &[String]) -> Result<(), String> {
    let primary = &emails[0];
    for other in emails.iter().skip(1) {
        let occupied: Option<i64> = tx
            .query_row(
                "SELECT contact_id FROM crm_contact_emails WHERE normalized=?1 AND contact_id<>?2 LIMIT 1",
                params![other, contact_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if let Some(owner) = occupied {
            if owner != contact_id {
                return Err(format!("Email {other} уже используется другим контактом"));
            }
        }
    }
    tx.execute("UPDATE contacts SET email=?2 WHERE id=?1", params![contact_id, primary])
        .map_err(err)?;
    // The trigger mirrors the new primary; prune removed addresses and extra aliases.
    tx.execute(
        "DELETE FROM crm_contact_emails WHERE contact_id=?1 AND normalized NOT IN (SELECT lower(value) FROM json_each(?2))",
        params![contact_id, serde_json::to_string(emails).map_err(err)?],
    )
    .map_err(err)?;
    for (index, email) in emails.iter().enumerate() {
        tx.execute(
            "INSERT INTO crm_contact_emails(contact_id,email,normalized,is_primary,source) VALUES(?1,?2,?3,?4,'manual')
             ON CONFLICT(contact_id,normalized) DO UPDATE SET email=excluded.email,is_primary=excluded.is_primary",
            params![contact_id, email, email, if index == 0 { 1 } else { 0 }],
        )
        .map_err(err)?;
    }
    Ok(())
}

pub(crate) fn save_contact(
    db: &mut Connection,
    id: Option<i64>,
    input: ContactInput,
) -> Result<ContactDetail, String> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let result = save_contact_tx(&tx, id, input)?;
    tx.commit().map_err(err)?;
    Ok(result)
}

fn save_contact_tx(tx: &Connection, id: Option<i64>, input: ContactInput) -> Result<ContactDetail, String> {
    let existing = match id {
        Some(id) => {
            let merged: bool = tx
                .query_row("SELECT merged_into_id IS NOT NULL FROM contacts WHERE id=?1", [id], |r| r.get(0))
                .optional()
                .map_err(err)?
                .unwrap_or(false);
            if merged {
                return Err("Контакт объединён с другим".into());
            }
            Some(contact_detail(tx, id)?)
        }
        None => None,
    };
    let emails = validate_email_list(&input.emails, existing.as_ref())?;
    let primary = emails[0].clone();
    // Any contact (including a different primary alias) owning this email is a duplicate.
    let occupied: Option<i64> = tx
        .query_row(
            "SELECT contact_id FROM crm_contact_emails WHERE normalized=?1 AND contact_id<>coalesce(?2,-1) LIMIT 1",
            params![primary, id],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    if let Some(owner) = occupied {
        return Err(format!("Контакт с email {primary} уже существует (ID {owner})"));
    }
    let (last, first, middle, name) = normalize_name_parts(&input, existing.as_ref());
    let contact_id = if let Some(contact_id) = id {
        tx.execute(
            "UPDATE contacts SET
                first_name=CASE WHEN ?2 IS NULL THEN first_name ELSE ?2 END,
                last_name=CASE WHEN ?3 IS NULL THEN last_name ELSE ?3 END,
                middle_name=CASE WHEN ?4 IS NULL THEN middle_name ELSE ?4 END,
                name=CASE WHEN ?5 IS NULL THEN name ELSE ?5 END,
                position=CASE WHEN ?6 IS NULL THEN position ELSE ?6 END,
                department=CASE WHEN ?7 IS NULL THEN department ELSE ?7 END,
                notes=CASE WHEN ?8 IS NULL THEN notes ELSE ?8 END,
                source='manual',updated_at=unixepoch()
             WHERE id=?1",
            params![
                contact_id,
                clean_any(input.first_name.clone()),
                clean_any(input.last_name.clone()),
                clean_any(input.middle_name.clone()),
                clean_any(input.name.clone()),
                clean_any(input.position.clone()),
                clean_any(input.department.clone()),
                clean_any(input.notes.clone()),
            ],
        )
        .map_err(err)?;
        // Recompute display name when name parts changed without explicit name.
        if input.name.is_none()
            && (input.last_name.is_some() || input.first_name.is_some() || input.middle_name.is_some())
        {
            tx.execute("UPDATE contacts SET name=?2 WHERE id=?1", params![contact_id, name])
                .map_err(err)?;
        }
        record_sources(
            tx,
            "contact",
            contact_id,
            "manual",
            &["email", "name", "first_name", "last_name", "middle_name", "position", "department", "notes"],
        )?;
        contact_id
    } else {
        tx.execute(
            "INSERT INTO contacts(email,name,first_name,last_name,middle_name,position,department,notes,source,data_updated_at,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'manual',unixepoch(),unixepoch(),unixepoch())",
            params![
                primary,
                name,
                first,
                last,
                middle,
                clean_opt(input.position.clone()),
                clean_opt(input.department.clone()),
                clean_opt(input.notes.clone()),
            ],
        )
        .map_err(err)?;
        tx.last_insert_rowid()
    };
    replace_contact_emails(tx, contact_id, &emails)?;
    if let Some(phones) = &input.phones {
        let primary_phone = replace_contact_phones(tx, contact_id, phones)?;
        tx.execute(
            "UPDATE contacts SET phone=?2,phone_normalized=?3 WHERE id=?1",
            params![
                contact_id,
                primary_phone,
                primary_phone
                    .as_deref()
                    .map(|p| {
                        let (part, _) = crate::crm::parse_ext(p);
                        crate::crm::normalize_phone(&part)
                    })
                    .filter(|p| !p.is_empty())
            ],
        )
        .map_err(err)?;
    }
    if let Some(org_ids) = &input.organization_ids {
        let mut clean = Vec::new();
        for org_id in org_ids {
            if *org_id <= 0 || clean.contains(org_id) {
                continue;
            }
            let found: bool = tx
                .query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1)", [org_id], |r| r.get(0))
                .map_err(err)?;
            if !found {
                return Err(format!("Организация {org_id} не найдена"));
            }
            clean.push(*org_id);
        }
        let keep=serde_json::to_string(&clean).map_err(err)?;
        tx.execute("INSERT OR IGNORE INTO crm_contact_org_exclusions(contact_id,organization_id) SELECT contact_id,organization_id FROM organization_contacts WHERE contact_id=?1 AND organization_id NOT IN (SELECT value FROM json_each(?2))",params![contact_id,keep]).map_err(err)?;
        tx.execute("DELETE FROM organization_contacts WHERE contact_id=?1", [contact_id])
            .map_err(err)?;
        for org_id in clean {
            tx.execute("DELETE FROM crm_contact_org_exclusions WHERE contact_id=?1 AND organization_id=?2",params![contact_id,org_id]).map_err(err)?;
            tx.execute("DELETE FROM crm_contact_org_quarantine WHERE contact_id=?1 AND organization_id=?2",params![contact_id,org_id]).map_err(err)?;
            tx.execute(
                "INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)",
                params![org_id, contact_id],
            )
            .map_err(err)?;
        }
    }
    contact_detail(tx, contact_id)
}

pub(crate) fn archive_contact(db: &Connection, id: i64, archived: bool) -> Result<(), String> {
    let changed = db
        .execute(
            "UPDATE contacts SET archived_at=CASE WHEN ?2 THEN unixepoch() ELSE NULL END,updated_at=unixepoch() WHERE id=?1",
            params![id, archived],
        )
        .map_err(err)?;
    if changed == 0 {
        return Err("Контакт не найден".into());
    }
    Ok(())
}

pub(crate) fn add_note(db: &Connection, entity_type: &str, entity_id: i64, body: &str) -> Result<NoteDto, String> {
    if !matches!(entity_type, "organization" | "contact") {
        return Err("Неизвестный тип карточки".into());
    }
    let body = body.trim();
    if body.is_empty() {
        return Err("Заметка не может быть пустой".into());
    }
    let exists: bool = match entity_type {
        "organization" => db
            .query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1)", [entity_id], |r| r.get(0))
            .map_err(err)?,
        _ => db
            .query_row("SELECT EXISTS(SELECT 1 FROM contacts WHERE id=?1)", [entity_id], |r| r.get(0))
            .map_err(err)?,
    };
    if !exists {
        return Err("Карточка не найдена".into());
    }
    db.execute(
        "INSERT INTO crm_notes(entity_type,entity_id,body,created_at,updated_at) VALUES(?1,?2,?3,unixepoch(),unixepoch())",
        params![entity_type, entity_id, body],
    )
    .map_err(err)?;
    let id = db.last_insert_rowid();
    Ok(NoteDto {
        id,
        entity_type: entity_type.to_string(),
        entity_id,
        body: body.to_string(),
        created_at: db
            .query_row("SELECT created_at FROM crm_notes WHERE id=?1", [id], |r| r.get(0))
            .unwrap_or(0),
        updated_at: db
            .query_row("SELECT updated_at FROM crm_notes WHERE id=?1", [id], |r| r.get(0))
            .unwrap_or(0),
    })
}

pub(crate) fn update_note(db: &Connection, id: i64, body: &str) -> Result<NoteDto, String> {
    let body = body.trim();
    if body.is_empty() {
        return Err("Заметка не может быть пустой".into());
    }
    let changed = db
        .execute(
            "UPDATE crm_notes SET body=?2,updated_at=unixepoch() WHERE id=?1",
            params![id, body],
        )
        .map_err(err)?;
    if changed == 0 {
        return Err("Заметка не найдена".into());
    }
    db.query_row(
        "SELECT id,entity_type,entity_id,body,created_at,updated_at FROM crm_notes WHERE id=?1",
        [id],
        |r| {
            Ok(NoteDto {
                id: r.get(0)?,
                entity_type: r.get(1)?,
                entity_id: r.get(2)?,
                body: r.get(3)?,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        },
    )
    .map_err(err)
}

pub(crate) fn delete_note(db: &Connection, id: i64) -> Result<(), String> {
    let changed = db.execute("DELETE FROM crm_notes WHERE id=?1", [id]).map_err(err)?;
    if changed == 0 {
        return Err("Заметка не найдена".into());
    }
    Ok(())
}

pub(crate) fn link_contact_organization(db: &Connection, contact_id: i64, organization_id: i64) -> Result<(), String> {
    let c: bool = db
        .query_row("SELECT EXISTS(SELECT 1 FROM contacts WHERE id=?1)", [contact_id], |r| r.get(0))
        .map_err(err)?;
    let o: bool = db
        .query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1)", [organization_id], |r| r.get(0))
        .map_err(err)?;
    if !c || !o {
        return Err("Контакт или организация не найдены".into());
    }
    let tx=db.unchecked_transaction().map_err(err)?;
    tx.execute("DELETE FROM crm_contact_org_quarantine WHERE contact_id=?1 AND organization_id=?2",params![contact_id,organization_id]).map_err(err)?;
    tx.execute("DELETE FROM crm_contact_org_exclusions WHERE contact_id=?1 AND organization_id=?2",params![contact_id,organization_id]).map_err(err)?;
    tx.execute(
        "INSERT OR IGNORE INTO organization_contacts(organization_id,contact_id) VALUES(?1,?2)",
        params![organization_id, contact_id],
    ).map_err(err)?;
    tx.commit().map_err(err)
}

pub(crate) fn unlink_contact_organization(db: &Connection, contact_id: i64, organization_id: i64) -> Result<(), String> {
    let tx=db.unchecked_transaction().map_err(err)?;
    tx.execute("INSERT OR IGNORE INTO crm_contact_org_exclusions(contact_id,organization_id) VALUES(?1,?2)",params![contact_id,organization_id]).map_err(err)?;
    // Unlinking a contact also stops automatically inherited correspondence
    // assignments. Explicitly assigned individual messages remain untouched.
    tx.execute("INSERT OR IGNORE INTO crm_mail_org_quarantine(local_id,organization_id)
        SELECT lo.local_id,lo.organization_id FROM crm_local_organizations lo JOIN local_headers h ON h.id=lo.local_id
        WHERE lo.organization_id=?2 AND lo.source<>'manual' AND
        lower(trim(json_extract(h.payload,'$.address'))) IN (
           SELECT lower(trim(email)) FROM contacts WHERE id=?1
           UNION SELECT normalized FROM crm_contact_emails WHERE contact_id=?1)",params![contact_id,organization_id]).map_err(err)?;
    tx.execute("INSERT OR IGNORE INTO crm_message_org_quarantine(message_id,organization_id)
        SELECT ml.message_id,q.organization_id FROM crm_mail_org_quarantine q JOIN local_mail l ON l.id=q.local_id
        JOIN mail_locations ml USING(account,folder,validity,uid)
        WHERE q.organization_id=?1 AND NOT EXISTS(SELECT 1 FROM crm_verified_mail_links lo JOIN local_mail ll ON ll.id=lo.local_id JOIN mail_locations m2 ON m2.account=ll.account AND m2.folder=ll.folder AND m2.validity=ll.validity AND m2.uid=ll.uid WHERE m2.message_id=ml.message_id AND lo.organization_id=q.organization_id)",[organization_id]).map_err(err)?;
    tx.execute("INSERT OR IGNORE INTO crm_assignment_pending(local_mail_id) SELECT local_id FROM crm_mail_org_quarantine WHERE organization_id=?1",[organization_id]).map_err(err)?;
    tx.execute("DELETE FROM organization_contacts WHERE organization_id=?1 AND contact_id=?2",params![organization_id,contact_id]).map_err(err)?;
    tx.execute("DELETE FROM crm_contact_org_quarantine WHERE contact_id=?1 AND organization_id=?2",params![contact_id,organization_id]).map_err(err)?;
    tx.commit().map_err(err)
}

pub(crate) fn duplicate_contacts_by_email(db: &Connection, address: &str) -> Result<Vec<i64>, String> {
    let normalized = crate::crm::normalize_email(address).unwrap_or_default();
    if normalized.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = db
        .prepare(
            "SELECT DISTINCT c.id FROM contacts c
             WHERE c.archived_at IS NULL AND c.merged_into_id IS NULL
               AND (lower(trim(c.email))=?1 OR EXISTS(SELECT 1 FROM crm_contact_emails e WHERE e.contact_id=c.id AND e.normalized=?1))
             ORDER BY c.id",
        )
        .map_err(err)?;
    let rows = stmt.query_map([normalized], |r| r.get(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

pub(crate) fn organizations_for_email(db: &Connection, address: &str) -> Result<Vec<i64>, String> {
    let Some(normalized) = crate::crm::normalize_email(address) else { return Ok(Vec::new()) };
    let domain = normalized.split_once('@').map(|(_, d)| d.to_string()).unwrap_or_default();
    let public = crate::crm::is_public_domain(&domain);
    let mut stmt = db
        .prepare(
            "SELECT DISTINCT o.id FROM organizations o
             WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL
               AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=o.id)
               AND (
                 EXISTS(SELECT 1 FROM crm_verified_contact_links oc JOIN contacts c ON c.id=oc.contact_id WHERE oc.organization_id=o.id AND c.archived_at IS NULL AND (lower(trim(c.email))=?1 OR EXISTS(SELECT 1 FROM crm_contact_emails e WHERE e.contact_id=c.id AND e.normalized=?1)))
                 OR EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND e.normalized=?1)
                 OR (?2<>'' AND NOT ?3 AND (EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=o.id AND d.source IN ('manual','dadata') AND d.domain=?2)
                    OR EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND e.source IN ('manual','dadata') AND substr(e.normalized,instr(e.normalized,'@')+1)=?2)))
               )
             ORDER BY o.id",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map(params![normalized, domain, public], |r| r.get(0))
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContactPanelCard {
    pub address: String,
    pub contact: Option<ContactDetail>,
    pub organizations: Vec<OrganizationDetail>,
    pub candidates: Vec<OrgRef>,
    pub suspect_organizations: Vec<OrgRef>,
    pub quarantined_organizations: Vec<OrgRef>,
    pub review_items: Vec<serde_json::Value>,
}

pub(crate) fn contact_card(db: &Connection, address: &str) -> Result<ContactPanelCard, String> {
    let normalized = crate::crm::normalize_email(address).unwrap_or_else(|| address.trim().to_lowercase());
    let contact_ids = duplicate_contacts_by_email(db, &normalized)?;
    let contact = if let Some(id) = contact_ids.first() {
        Some(contact_detail(db, *id)?)
    } else {
        None
    };
    let mut org_ids = organizations_for_email(db, &normalized)?;
    let mut suspect_organizations=Vec::new();
    let mut quarantined_organizations=Vec::new();
    let mut confirmed_ids=Vec::new();
    if let Some(ref contact)=contact {
        for org in &contact.organizations {
            let (active,suspect):(bool,bool)=db.query_row("SELECT archived_at IS NULL AND merged_into_id IS NULL, EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=organizations.id) FROM organizations WHERE id=?1",[org.id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
            if !active {continue;}
            let quarantined:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM crm_contact_org_quarantine WHERE contact_id=?1 AND organization_id=?2)",params![contact.id,org.id],|r|r.get(0)).map_err(err)?;
            if suspect {suspect_organizations.push(org.clone());} else if quarantined {quarantined_organizations.push(org.clone());} else {confirmed_ids.push(org.id);}
        }
    }
    // Pending review items may reference candidate organizations that are not yet linked by domain/email.
    {
        let mut stmt = db
            .prepare("SELECT DISTINCT organization_id FROM crm_review_items WHERE status='pending' AND organization_id IS NOT NULL AND (email=?1 OR (contact_id IS NOT NULL AND contact_id IN (SELECT value FROM json_each(?2))))")
            .map_err(err)?;
        let rows = stmt
            .query_map(params![normalized, serde_json::to_string(&contact_ids).map_err(err)?], |r| r.get::<_, i64>(0))
            .map_err(err)?;
        for org_id in rows.flatten() {
            if !org_ids.contains(&org_id) {
                org_ids.push(org_id);
            }
        }
    }
    let mut organizations = Vec::new();
    for org_id in &confirmed_ids {
        if let Ok(detail) = organization_detail(db, *org_id) {
            organizations.push(detail);
        }
    }
    let mut candidates: Vec<OrgRef> = Vec::new();
    for id in org_ids {
        let candidate=db.query_row("SELECT id,inn,coalesce(name,short_name) FROM organizations o WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id)",[id],|r|Ok(OrgRef{id:r.get(0)?,inn:r.get(1)?,name:r.get(2)?})).optional().map_err(err)?;
        if let Some(candidate)=candidate {candidates.push(candidate);}
    }
    // Also expose organizations matching the corporate domain as candidates even when ambiguous,
    // without linking anything automatically.
    if let Some(domain) = normalized.split_once('@').map(|(_, d)| d.to_string()).filter(|d| !crate::crm::is_public_domain(d)) {
        let mut stmt = db
            .prepare("SELECT DISTINCT o.id,o.inn,coalesce(o.name,o.short_name) FROM organizations o WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=o.id) AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations s WHERE s.id=o.id) AND (EXISTS(SELECT 1 FROM crm_organization_domains d WHERE d.organization_id=o.id AND d.domain=?1) OR EXISTS(SELECT 1 FROM crm_organization_emails e WHERE e.organization_id=o.id AND substr(e.normalized,instr(e.normalized,'@')+1)=?1)) ORDER BY o.id LIMIT 20")
            .map_err(err)?;
        let rows = stmt
            .query_map([domain], |r| Ok(OrgRef { id: r.get(0)?, inn: r.get(1)?, name: r.get(2)? }))
            .map_err(err)?;
        for candidate in rows.flatten() {
            if !candidates.iter().any(|c| c.id == candidate.id) {
                candidates.push(candidate);
            }
        }
    }
    let mut stmt = db
        .prepare("SELECT json_object('id',id,'kind',kind,'email',email,'inn',inn,'kpp',kpp,'organizationId',organization_id,'contactId',contact_id,'messageId',message_id,'localId',local_id,'confidence',confidence,'source',source,'status',status,'payload',json(payload_json),'createdAt',created_at) FROM crm_review_items WHERE status='pending' AND (email=?1 OR (contact_id IS NOT NULL AND contact_id IN (SELECT value FROM json_each(?2)))) ORDER BY created_at DESC LIMIT 30")
        .map_err(err)?;
    let review_items = stmt
        .query_map(params![normalized, serde_json::to_string(&contact_ids).map_err(err)?], |r| r.get::<_, String>(0))
        .map_err(err)?
        .filter_map(|row| row.ok())
        .filter_map(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .collect();
    Ok(ContactPanelCard {
        address: normalized,
        contact,
        organizations,
        candidates,
        suspect_organizations,
        quarantined_organizations,
        review_items,
    })
}

// Shared exact-address participant predicate for both conversation scopes.
// This includes incoming, To, Cc and Reply-To without matching whole domains.
const HISTORY_PARTICIPANT_MATCH: &str = "(lower(trim(json_extract(h.payload,'$.address'))) IN (SELECT email FROM related WHERE email<>'')
                 OR EXISTS(SELECT 1 FROM json_each(h.payload,'$.to') WHERE lower(CASE WHEN instr(value,'<')>0 AND instr(value,'>')>instr(value,'<') THEN trim(substr(value,instr(value,'<')+1,instr(value,'>')-instr(value,'<')-1)) ELSE trim(value) END) IN (SELECT email FROM related WHERE email<>''))
                 OR EXISTS(SELECT 1 FROM json_each(h.payload,'$.cc') WHERE lower(CASE WHEN instr(value,'<')>0 AND instr(value,'>')>instr(value,'<') THEN trim(substr(value,instr(value,'<')+1,instr(value,'>')-instr(value,'<')-1)) ELSE trim(value) END) IN (SELECT email FROM related WHERE email<>''))
                 OR EXISTS(SELECT 1 FROM json_each(h.payload,'$.reply_to') WHERE lower(CASE WHEN instr(value,'<')>0 AND instr(value,'>')>instr(value,'<') THEN trim(substr(value,instr(value,'<')+1,instr(value,'>')-instr(value,'<')-1)) ELSE trim(value) END) IN (SELECT email FROM related WHERE email<>'')))";

// Keep organization conversation, statistics and AI evidence on one membership rule.
// Only the account scope and pagination predicate differ between callers.
fn organization_mail_cte(history: bool) -> String {
    let (org, accounts, cursor) = if history {
        ("?2", "SELECT value AS account_key FROM json_each(?1)", "AND (?3 IS NULL OR (l.date_utc,l.account,l.folder,l.validity,l.uid)<(?3,?4,?5,?6,?7))")
    } else {
        ("?1", "SELECT DISTINCT account AS account_key FROM local_mail", "")
    };
    format!("WITH eligible_contacts AS (
                SELECT oc.contact_id FROM crm_verified_contact_links oc
                JOIN contacts c ON c.id=oc.contact_id AND c.archived_at IS NULL AND c.merged_into_id IS NULL
                JOIN organizations o ON o.id=oc.organization_id AND o.archived_at IS NULL AND o.merged_into_id IS NULL
                WHERE oc.organization_id={org}
                  AND NOT EXISTS(SELECT 1 FROM own_organizations x WHERE x.organization_id=o.id)
                  AND NOT EXISTS(SELECT 1 FROM crm_suspect_organizations x WHERE x.id=o.id)
                  AND NOT EXISTS(SELECT 1 FROM organization_contacts other JOIN organizations oo ON oo.id=other.organization_id
                     WHERE other.contact_id=c.id AND other.organization_id<>{org} AND oo.archived_at IS NULL AND oo.merged_into_id IS NULL)
             ), candidate_addresses AS (
                SELECT lower(trim(c.email)) AS email, c.id AS contact_id FROM eligible_contacts ec JOIN contacts c ON c.id=ec.contact_id
                UNION
                SELECT e.normalized,e.contact_id FROM eligible_contacts ec JOIN crm_contact_emails e ON e.contact_id=ec.contact_id
             ), related AS (
                SELECT DISTINCT a.email FROM candidate_addresses a WHERE a.email<>''
                  AND NOT EXISTS(SELECT 1 FROM contacts other WHERE other.id<>a.contact_id AND other.archived_at IS NULL AND other.merged_into_id IS NULL
                    AND (lower(trim(other.email))=a.email OR EXISTS(SELECT 1 FROM crm_contact_emails e WHERE e.contact_id=other.id AND e.normalized=a.email)))
                  AND NOT EXISTS(SELECT 1 FROM ({accounts}) k WHERE lower(trim(json_extract(k.account_key,'$[2]')))=a.email)
             ), linked_messages AS (
                SELECT message_id FROM crm_verified_message_links WHERE organization_id={org}
                UNION
                SELECT ml.message_id FROM crm_verified_mail_links lo
                  JOIN local_mail l ON l.id=lo.local_id
                  JOIN mail_locations ml ON ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid
                  WHERE lo.organization_id={org}
             ), local_ids AS (
                SELECT lo.local_id AS id FROM crm_verified_mail_links lo WHERE lo.organization_id={org}
                UNION
                SELECT l.id FROM linked_messages lm
                  JOIN mail_locations ml ON ml.message_id=lm.message_id
                  JOIN local_mail l ON l.account=ml.account AND l.folder=ml.folder AND l.validity=ml.validity AND l.uid=ml.uid
                UNION
                SELECT l.id FROM local_mail l JOIN headers h USING(account,folder,validity,uid)
                WHERE l.account IN ({accounts})
                  {cursor}
                  AND {HISTORY_PARTICIPANT_MATCH}
                  AND NOT EXISTS(SELECT 1 FROM crm_mail_org_quarantine q WHERE q.local_id=l.id AND q.organization_id={org})
                  AND NOT EXISTS(SELECT 1 FROM crm_verified_mail_links lo WHERE lo.local_id=l.id AND lo.organization_id<>{org})
                  AND NOT EXISTS(SELECT 1 FROM mail_locations ml
                      JOIN crm_message_org_quarantine q ON q.message_id=ml.message_id AND q.organization_id={org}
                      WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid)
                  AND NOT EXISTS(SELECT 1 FROM mail_locations ml
                      JOIN crm_verified_message_links om ON om.message_id=ml.message_id AND om.organization_id<>{org}
                      WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid)
                  AND NOT EXISTS(SELECT 1 FROM mail_locations ml JOIN mail_locations other ON other.message_id=ml.message_id
                      JOIN local_mail ll ON ll.account=other.account AND ll.folder=other.folder AND ll.validity=other.validity AND ll.uid=other.uid
                      JOIN crm_verified_mail_links lo ON lo.local_id=ll.id AND lo.organization_id<>{org}
                      WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid)
             ), scoped_local_ids AS (
                SELECT l.id FROM local_ids li JOIN local_mail l ON l.id=li.id
                WHERE l.account IN ({accounts})
                  AND NOT EXISTS(SELECT 1 FROM crm_mail_org_quarantine q WHERE q.local_id=l.id AND q.organization_id={org})
                  AND NOT EXISTS(SELECT 1 FROM crm_verified_mail_links lo WHERE lo.local_id=l.id AND lo.organization_id<>{org})
                  AND NOT EXISTS(SELECT 1 FROM mail_locations ml
                    JOIN crm_message_org_quarantine q ON q.message_id=ml.message_id AND q.organization_id={org}
                    WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid)
                  AND NOT EXISTS(SELECT 1 FROM mail_locations ml
                    JOIN crm_verified_message_links om ON om.message_id=ml.message_id AND om.organization_id<>{org}
                    WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid)
                  AND NOT EXISTS(SELECT 1 FROM mail_locations ml JOIN mail_locations other ON other.message_id=ml.message_id
                    JOIN local_mail ll ON ll.account=other.account AND ll.folder=other.folder AND ll.validity=other.validity AND ll.uid=other.uid
                    JOIN crm_verified_mail_links lo ON lo.local_id=ll.id AND lo.organization_id<>{org}
                    WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid)
                  AND NOT EXISTS(SELECT 1 FROM mail_locations ml JOIN mail_locations other ON other.message_id=ml.message_id
                    JOIN local_mail ll ON ll.account=other.account AND ll.folder=other.folder AND ll.validity=other.validity AND ll.uid=other.uid
                    JOIN crm_mail_org_quarantine q ON q.local_id=ll.id AND q.organization_id={org}
                    WHERE ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid)
             ), verified AS (
                SELECT DISTINCT ml.message_id FROM scoped_local_ids li JOIN local_mail l ON l.id=li.id
                JOIN mail_locations ml USING(account,folder,validity,uid)
             )")
}

pub(crate) fn organization_archive_mail_cte() -> String {
    organization_mail_cte(false)
}

pub(crate) fn organization_history_page(
    db: &Connection,
    accounts: &[MailPageAccount],
    organization_id: i64,
    cursor: Option<&UnifiedMailCursor>,
    limit: u32,
) -> Result<UnifiedMailPage, String> {
    let size = limit.clamp(1, 500) as usize;
    let keys: Vec<String> = accounts
        .iter()
        .map(|a| serde_json::json!([a.host, a.port, a.login]).to_string())
        .collect();
    let logins: std::collections::HashMap<String, String> = keys
        .iter()
        .cloned()
        .zip(accounts.iter().map(|a| a.login.clone()))
        .collect();
    let keys_json = serde_json::to_string(&keys).map_err(err)?;
    let membership = organization_mail_cte(true);
    let mut stmt = db
        .prepare(&format!(
            "{membership}
             SELECT h.payload,h.account,h.folder,h.validity,h.uid,0,h.date_utc
             FROM local_headers h JOIN scoped_local_ids li ON li.id=h.id
             WHERE h.account IN (SELECT value FROM json_each(?1))
               AND (?3 IS NULL OR (h.date_utc,h.account,h.folder,h.validity,h.uid)<(?3,?4,?5,?6,?7))
             ORDER BY h.date_utc DESC,h.account DESC,h.folder DESC,h.validity DESC,h.uid DESC
             LIMIT ?8",
        ))
        .map_err(err)?;
    let rows = stmt
        .query_map(
            params![
                keys_json,
                organization_id,
                cursor.map(|c| c.date_utc),
                cursor.map(|c| c.account_key.as_str()),
                cursor.map(|c| c.folder.as_str()),
                cursor.map(|c| c.validity),
                cursor.map(|c| c.uid),
                size as i64 + 1
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u32>(3)?,
                    r.get::<_, u32>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            },
        )
        .map_err(err)?;
    let mut items = Vec::new();
    let mut last = None;
    let mut has_more = false;
    for row in rows {
        let (payload, account_key, folder, validity, uid, starred, date_utc) = row.map_err(err)?;
        if items.len() == size {
            has_more = true;
            break;
        }
        let mut header: Incoming = serde_json::from_str(&payload).map_err(err)?;
        header.preview.clear();
        let login = logins
            .get(&account_key)
            .cloned()
            .ok_or("Unknown cached account")?;
        items.push(UnifiedMailItem {
            account_key: account_key.clone(),
            login,
            header,
        });
        last = Some(UnifiedMailCursor {
            rank: 0,
            starred,
            date_utc,
            account_key,
            folder,
            validity,
            uid,
        });
    }
    let more = has_more && last.is_some();
    Ok(UnifiedMailPage {
        items,
        next_cursor: if more { last } else { None },
    })
}


pub(crate) fn contact_history_page(
    db: &Connection,
    accounts: &[MailPageAccount],
    contact_id: i64,
    cursor: Option<&UnifiedMailCursor>,
    limit: u32,
) -> Result<UnifiedMailPage, String> {
    let size = limit.clamp(1, 500) as usize;
    let keys: Vec<String> = accounts
        .iter()
        .map(|a| serde_json::json!([a.host, a.port, a.login]).to_string())
        .collect();
    let logins: std::collections::HashMap<String, String> = keys
        .iter()
        .cloned()
        .zip(accounts.iter().map(|a| a.login.clone()))
        .collect();
    let keys_json = serde_json::to_string(&keys).map_err(err)?;
    let mut stmt = db
        .prepare(&format!(
            "WITH related AS (
                SELECT lower(trim(email)) AS email FROM contacts WHERE id=?2
                UNION
                SELECT normalized FROM crm_contact_emails WHERE contact_id=?2
             )
             SELECT h.payload,h.account,h.folder,h.validity,h.uid,0,h.date_utc
             FROM local_headers h
             WHERE h.account IN (SELECT value FROM json_each(?1))
               AND {HISTORY_PARTICIPANT_MATCH}
               AND (?3 IS NULL OR (h.date_utc,h.account,h.folder,h.validity,h.uid)<(?3,?4,?5,?6,?7))
             ORDER BY h.date_utc DESC,h.account DESC,h.folder DESC,h.validity DESC,h.uid DESC
             LIMIT ?8",
        ))
        .map_err(err)?;
    let rows = stmt
        .query_map(
            params![
                keys_json,
                contact_id,
                cursor.map(|c| c.date_utc),
                cursor.map(|c| c.account_key.as_str()),
                cursor.map(|c| c.folder.as_str()),
                cursor.map(|c| c.validity),
                cursor.map(|c| c.uid),
                size as i64 + 1
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u32>(3)?,
                    r.get::<_, u32>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            },
        )
        .map_err(err)?;
    let mut items = Vec::new();
    let mut last = None;
    let mut has_more = false;
    for row in rows {
        let (payload, account_key, folder, validity, uid, starred, date_utc) = row.map_err(err)?;
        if items.len() == size {
            has_more = true;
            break;
        }
        let mut header: Incoming = serde_json::from_str(&payload).map_err(err)?;
        header.preview.clear();
        let login = logins
            .get(&account_key)
            .cloned()
            .ok_or("Unknown cached account")?;
        items.push(UnifiedMailItem {
            account_key: account_key.clone(),
            login,
            header,
        });
        last = Some(UnifiedMailCursor {
            rank: 0,
            starred,
            date_utc,
            account_key,
            folder,
            validity,
            uid,
        });
    }
    let more = has_more && last.is_some();
    Ok(UnifiedMailPage {
        items,
        next_cursor: if more { last } else { None },
    })
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command(async)]
pub(crate) fn crm_list_organizations(filter: Option<OrgListFilter>, app_handle: tauri::AppHandle) -> Result<OrgListPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    org_list(&db, &filter.unwrap_or_default())
}

#[tauri::command(async)]
pub(crate) fn crm_organization_detail(id: i64, app_handle: tauri::AppHandle) -> Result<OrganizationDetail, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    organization_detail(&db, id)
}

#[tauri::command(async)]
pub(crate) fn crm_create_organization(input: OrganizationInput, app_handle: tauri::AppHandle) -> Result<OrganizationDetail, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    save_organization(&mut db, None, input)
}

#[tauri::command(async)]
pub(crate) fn crm_update_organization(id: i64, input: OrganizationInput, app_handle: tauri::AppHandle) -> Result<OrganizationDetail, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    save_organization(&mut db, Some(id), input)
}

#[tauri::command(async)]
pub(crate) fn crm_archive_organization(id: i64, archived: bool, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    archive_organization(&db, id, archived)
}

#[tauri::command(async)]
pub(crate) fn crm_save_branch(input: BranchInput, app_handle: tauri::AppHandle) -> Result<BranchDto, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    save_branch(&db, input)
}

#[tauri::command(async)]
pub(crate) fn crm_delete_branch(id: i64, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    delete_branch(&db, id)
}

#[tauri::command(async)]
pub(crate) fn crm_list_contacts(filter: Option<ContactListFilter>, app_handle: tauri::AppHandle) -> Result<ContactListPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    contact_list(&db, &filter.unwrap_or_default())
}

#[tauri::command(async)]
pub(crate) fn crm_contact_detail(id: i64, app_handle: tauri::AppHandle) -> Result<ContactDetail, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    contact_detail(&db, id)
}

#[tauri::command(async)]
pub(crate) fn crm_create_contact(input: ContactInput, app_handle: tauri::AppHandle) -> Result<ContactDetail, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    save_contact(&mut db, None, input)
}

#[tauri::command(async)]
pub(crate) fn crm_update_contact(id: i64, input: ContactInput, app_handle: tauri::AppHandle) -> Result<ContactDetail, String> {
    let mut db = open_cache(&cache_path(&app_handle)?)?;
    save_contact(&mut db, Some(id), input)
}

#[tauri::command(async)]
pub(crate) fn crm_archive_contact(id: i64, archived: bool, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    archive_contact(&db, id, archived)
}

#[tauri::command(async)]
pub(crate) fn crm_add_note(entity_type: String, entity_id: i64, body: String, app_handle: tauri::AppHandle) -> Result<NoteDto, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    add_note(&db, &entity_type, entity_id, &body)
}

#[tauri::command(async)]
pub(crate) fn crm_update_note(id: i64, body: String, app_handle: tauri::AppHandle) -> Result<NoteDto, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    update_note(&db, id, &body)
}

#[tauri::command(async)]
pub(crate) fn crm_delete_note(id: i64, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    delete_note(&db, id)
}

#[tauri::command(async)]
pub(crate) fn crm_link_contact_organization(contact_id: i64, organization_id: i64, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    link_contact_organization(&db, contact_id, organization_id)
}

#[tauri::command(async)]
pub(crate) fn crm_unlink_contact_organization(contact_id: i64, organization_id: i64, app_handle: tauri::AppHandle) -> Result<(), String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    unlink_contact_organization(&db, contact_id, organization_id)
}

#[tauri::command(async)]
pub(crate) fn crm_contact_card(address: String, app_handle: tauri::AppHandle) -> Result<ContactPanelCard, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    contact_card(&db, &address)
}

#[tauri::command(async)]
pub(crate) fn crm_organization_history_page(
    accounts: Vec<MailPageAccount>,
    organization_id: i64,
    cursor: Option<UnifiedMailCursor>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<UnifiedMailPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    organization_history_page(&db, &accounts, organization_id, cursor.as_ref(), limit.unwrap_or(100))
}

#[tauri::command(async)]
pub(crate) fn crm_contact_history_page(
    accounts: Vec<MailPageAccount>,
    contact_id: i64,
    cursor: Option<UnifiedMailCursor>,
    limit: Option<u32>,
    app_handle: tauri::AppHandle,
) -> Result<UnifiedMailPage, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    contact_history_page(&db, &accounts, contact_id, cursor.as_ref(), limit.unwrap_or(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        open_cache(std::path::Path::new(":memory:")).unwrap()
    }

    fn inn(prefix: &str) -> String {
        let weights = [2u32, 4, 10, 3, 5, 9, 4, 6, 8];
        let sum: u32 = prefix.chars().zip(weights).map(|(c, w)| c.to_digit(10).unwrap() * w).sum();
        format!("{prefix}{}", sum % 11 % 10)
    }

    fn org(db: &mut Connection, inn_value: &str, name: &str) -> OrganizationDetail {
        save_organization(
            db,
            None,
            OrganizationInput { inn: inn_value.into(), name: Some(name.into()), ..Default::default() },
        )
        .unwrap()
    }

    #[test]
    fn organization_edit_clears_explicit_fields_preserves_omitted_and_validates_requisites() {
        let mut db = memory();
        let manager = crate::crm::assignment::save_manager(&db, crate::crm::assignment::ManagerInput { name: "Анна".into(), ..Default::default() }).unwrap();
        let created = save_organization(
            &mut db,
            None,
            OrganizationInput {
                inn: "7707083893".into(),
                name: Some("ООО Ромашка".into()),
                short_name: Some("Ромашка".into()),
                kpp: Some("773601001".into()),
                ogrn: Some("1027700132195".into()),
                legal_address: Some("Москва, ул. Ленина, 1".into()),
                actual_address: Some("Москва, ул. Мира, 2".into()),
                region: Some("Москва".into()),
                city: Some("Москва".into()),
                federal_district: Some("ЦФО".into()),
                website: Some("https://www.Romashka.ru/about".into()),
                service_region: Some("Центр".into()),
                notes: Some("Заметка".into()),
                manager_id: Some(Some(manager.id)),
                phones: Some(vec!["+7 (495) 111-22-33".into(), "+7 (495) 111-22-33 доб. 5".into()]),
                emails: Some(vec!["Office@Romashka.ru".into(), "sales@romashka.ru".into()]),
                domains: None,
            },
        )
        .unwrap();
        assert_eq!(created.domains, vec!["romashka.ru".to_string()]);
        assert_eq!(created.phones.len(), 2);
        assert_eq!(created.emails, vec!["office@romashka.ru".to_string(), "sales@romashka.ru".to_string()]);
        assert_eq!(created.manager.as_ref().map(|m| m.id), Some(manager.id));

        // Omitted fields preserve existing values.
        let partial = save_organization(&mut db, Some(created.id), OrganizationInput { inn: String::new(), notes: Some("Новая заметка".into()), ..Default::default() }).unwrap();
        assert_eq!(partial.notes.as_deref(), Some("Новая заметка"));
        assert_eq!(partial.website.as_deref(), Some("https://www.Romashka.ru/about"));
        assert_eq!(partial.kpp.as_deref(), Some("773601001"));
        assert_eq!(partial.manager.as_ref().map(|m| m.id), Some(manager.id));
        assert_eq!(partial.phones.len(), 2);
        assert_eq!(partial.domains, vec!["romashka.ru".to_string()]);

        // Explicit empty/null clears optional fields, removes the old website-derived domain and clears the manager.
        let cleared = save_organization(
            &mut db,
            Some(created.id),
            OrganizationInput {
                inn: String::new(),
                kpp: Some(String::new()),
                ogrn: Some(String::new()),
                website: Some(String::new()),
                region: Some(String::new()),
                manager_id: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(cleared.kpp.is_none());
        assert!(cleared.ogrn.is_none());
        assert!(cleared.website.is_none());
        assert!(cleared.region.is_none());
        assert!(cleared.domains.is_empty(), "old website-derived domain must be removed");
        assert!(cleared.manager.is_none());
        assert_eq!(cleared.name.as_deref(), Some("ООО Ромашка"));
        assert_eq!(cleared.phones.len(), 2);

        // JSON contract: missing managerId preserves, explicit null clears.
        let omitted: OrganizationInput = serde_json::from_str(r#"{"inn":"7707083893"}"#).unwrap();
        assert_eq!(omitted.manager_id, None);
        let explicit_null: OrganizationInput = serde_json::from_str(r#"{"inn":"7707083893","managerId":null}"#).unwrap();
        assert_eq!(explicit_null.manager_id, Some(None));
        let explicit_id: OrganizationInput = serde_json::from_str(&format!(r#"{{"inn":"7707083893","managerId":{}}}"#, manager.id)).unwrap();
        assert_eq!(explicit_id.manager_id, Some(Some(manager.id)));

        // Validation and conflict checks.
        assert!(save_organization(&mut db, None, OrganizationInput { inn: "7707083894".into(), ..Default::default() }).is_err());
        assert!(save_organization(&mut db, None, OrganizationInput { inn: "7707083893".into(), kpp: Some("123".into()), ..Default::default() }).is_err());
        assert!(save_organization(&mut db, None, OrganizationInput { inn: "7707083893".into(), ogrn: Some("1027700132196".into()), ..Default::default() }).is_err());
        let other = org(&mut db, &inn("770708380"), "Другая");
        let conflict = save_organization(&mut db, Some(other.id), OrganizationInput { inn: "7707083893".into(), ..Default::default() });
        assert!(conflict.unwrap_err().contains("уже существует"));
        // Inactive manager cannot be assigned on create/update.
        let inactive = crate::crm::assignment::save_manager(&db, crate::crm::assignment::ManagerInput { name: "Олег".into(), active: Some(false), ..Default::default() }).unwrap();
        assert!(save_organization(&mut db, None, OrganizationInput { inn: inn("770708391"), manager_id: Some(Some(inactive.id)), ..Default::default() }).is_err());

        // Archived and merged same-INN records produce explicit errors instead of duplicates.
        archive_organization(&db, created.id, true).unwrap();
        let archived_err = save_organization(&mut db, None, OrganizationInput { inn: "7707083893".into(), ..Default::default() }).unwrap_err();
        assert!(archived_err.contains("архиве"));
        db.execute("UPDATE organizations SET merged_into_id=?2 WHERE id=?1", params![created.id, other.id]).unwrap();
        let merged_err = save_organization(&mut db, None, OrganizationInput { inn: "7707083893".into(), ..Default::default() }).unwrap_err();
        assert!(merged_err.contains("объединена"));
    }

    #[test]
    fn branches_with_different_kpp_are_stored_separately_and_validated() {
        let mut db = memory();
        let head = save_organization(&mut db, None, OrganizationInput {
            inn: "7707083893".into(), name: Some("Головная".into()), kpp: Some("773601001".into()), ..Default::default()
        }).unwrap();
        let branch = save_organization(&mut db, None, OrganizationInput {
            inn: "7707083893".into(), name: Some("Филиал".into()), kpp: Some("773602001".into()), ..Default::default()
        }).unwrap();
        assert_eq!(branch.id, head.id, "same INN with another KPP is a branch of the same card");
        assert_eq!(branch.branches.len(), 1);
        assert_eq!(branch.branches[0].kpp.as_deref(), Some("773602001"));
        assert_eq!(branch.branches[0].name.as_deref(), Some("Филиал"));

        // Same INN and same KPP is still a duplicate error.
        assert!(save_organization(&mut db, None, OrganizationInput {
            inn: "7707083893".into(), kpp: Some("773601001".into()), ..Default::default()
        }).is_err());

        assert!(save_branch(&db, BranchInput { organization_id: head.id, kpp: Some("12".into()), ..Default::default() }).is_err());
        assert!(save_branch(&db, BranchInput { organization_id: 9999, kpp: Some("773603001".into()), ..Default::default() }).is_err());
        let added = save_branch(&db, BranchInput {
            organization_id: head.id, kpp: Some("773603001".into()), name: Some("Подразделение".into()), city: Some("Казань".into()), ..Default::default()
        }).unwrap();
        assert_eq!(added.kpp.as_deref(), Some("773603001"));
        let edited = save_branch(&db, BranchInput { id: Some(added.id), organization_id: head.id, kpp: Some("773603001".into()), name: Some("Обновлено".into()), ..Default::default() }).unwrap();
        assert_eq!(edited.name.as_deref(), Some("Обновлено"));
        delete_branch(&db, added.id).unwrap();
        let detail = organization_detail(&db, head.id).unwrap();
        assert_eq!(detail.branches.len(), 1);
        assert_eq!(detail.branches[0].kpp.as_deref(), Some("773602001"));
    }

    #[test]
    fn contacts_support_multiple_emails_phones_extensions_and_validation() {
        let mut db = memory();
        let org_detail = org(&mut db, "7707083893", "ООО Ромашка");
        let contact = save_contact(&mut db, None, ContactInput {
            emails: Some(vec!["A@Example.ru".into(), "alias@example.ru".into(), "a@example.ru".into()]),
            phones: Some(vec!["+7 (999) 111-22-33 доб. 5".into(), "8 999 111 22 34".into(), "+7 999 111 22 33 доб. 5".into()]),
            first_name: Some("Иван".into()),
            last_name: Some("Петров".into()),
            middle_name: Some("Сергеевич".into()),
            position: Some("Директор".into()),
            department: Some("Продажи".into()),
            organization_ids: Some(vec![org_detail.id]),
            ..Default::default()
        }).unwrap();
        assert_eq!(contact.email, "a@example.ru");
        assert_eq!(contact.name.as_deref(), Some("Петров Иван Сергеевич"));
        assert_eq!(contact.emails.len(), 2, "duplicate normalized email must be deduplicated");
        assert_eq!(contact.phones.len(), 2, "duplicate normalized phone+ext must be deduplicated");
        assert_eq!(contact.phones[0].normalized, "79991112233");
        assert_eq!(contact.phones[0].ext.as_deref(), Some("5"));
        assert_eq!(contact.phones[1].normalized, "79991112234");
        assert_eq!(contact.organizations.len(), 1);

        // Another contact cannot claim an existing email.
        let dup = save_contact(&mut db, None, ContactInput { emails: Some(vec!["alias@example.ru".into()]), ..Default::default() });
        assert!(dup.unwrap_err().contains("уже существует"));
        assert!(save_contact(&mut db, None, ContactInput { emails: Some(vec!["bad".into()]), ..Default::default() }).is_err());
        assert!(save_contact(&mut db, None, ContactInput { emails: Some(vec![]), ..Default::default() }).is_err());
        assert!(save_contact(&mut db, None, ContactInput { emails: Some(vec!["x@example.ru".into()]), organization_ids: Some(vec![9999]), ..Default::default() }).is_err());

        // Updating can remove aliases and preserve omitted fields.
        let updated = save_contact(&mut db, Some(contact.id), ContactInput {
            emails: Some(vec!["a@example.ru".into()]), position: Some("Генеральный директор".into()), ..Default::default()
        }).unwrap();
        assert_eq!(updated.emails.len(), 1);
        assert_eq!(updated.position.as_deref(), Some("Генеральный директор"));
        assert_eq!(updated.first_name.as_deref(), Some("Иван"));
        assert_eq!(updated.phones.len(), 2);

        // Link/unlink organization and archive/restore.
        let org2 = org(&mut db, &inn("770708380"), "Вторая");
        link_contact_organization(&db, contact.id, org2.id).unwrap();
        assert_eq!(contact_detail(&db, contact.id).unwrap().organizations.len(), 2);
        unlink_contact_organization(&db, contact.id, org2.id).unwrap();
        assert_eq!(contact_detail(&db, contact.id).unwrap().organizations.len(), 1);
        assert!(link_contact_organization(&db, contact.id, 9999).is_err());
        archive_contact(&db, contact.id, true).unwrap();
        assert!(duplicate_contacts_by_email(&db, "a@example.ru").unwrap().is_empty());
        assert_eq!(contact_list(&db, &ContactListFilter { archived: Some(true), ..Default::default() }).unwrap().total, 1);
        archive_contact(&db, contact.id, false).unwrap();
        assert_eq!(duplicate_contacts_by_email(&db, "A@example.ru").unwrap(), vec![contact.id]);
    }

    #[test]
    fn organization_and_contact_lists_search_sort_and_paginate() {
        let mut db = memory();
        let o1 = save_organization(&mut db, None, OrganizationInput {
            inn: "7707083893".into(), name: Some("Альфа Ромашка".into()), city: Some("Москва".into()), region: Some("Москва".into()),
            phones: Some(vec!["+7 (495) 111-22-33".into()]), emails: Some(vec!["office@alpha.ru".into()]), domains: Some(vec!["alpha.ru".into()]), ..Default::default()
        }).unwrap();
        let o2 = save_organization(&mut db, None, OrganizationInput {
            inn: inn("773605000"), name: Some("Бета Казань".into()), city: Some("Казань".into()), region: Some("Татарстан".into()),
            phones: Some(vec!["+7 (843) 222-33-44".into()]), domains: Some(vec!["beta.ru".into()]), ..Default::default()
        }).unwrap();
        let o3 = org(&mut db, &inn("770708380"), "Гамма");
        let c1 = save_contact(&mut db, None, ContactInput {
            emails: Some(vec!["ivan@alpha.ru".into()]), first_name: Some("Иван".into()), last_name: Some("Петров".into()),
            phones: Some(vec!["+7 999 000-00-01".into()]), organization_ids: Some(vec![o1.id]), ..Default::default()
        }).unwrap();
        let c2 = save_contact(&mut db, None, ContactInput {
            emails: Some(vec!["maria@beta.ru".into()]), first_name: Some("Мария".into()), last_name: Some("Иванова".into()),
            phones: Some(vec!["+7 999 000-00-02".into()]), organization_ids: Some(vec![o2.id]), ..Default::default()
        }).unwrap();

        let page1 = org_list(&db, &OrgListFilter { limit: Some(2), ..Default::default() }).unwrap();
        assert_eq!(page1.total, 3);
        assert_eq!(page1.items.len(), 2);
        assert_eq!(page1.next_offset, Some(2));
        let page2 = org_list(&db, &OrgListFilter { limit: Some(2), offset: Some(2), ..Default::default() }).unwrap();
        assert_eq!(page2.items.len(), 1);
        assert_eq!(page2.next_offset, None);
        let mut all_ids: Vec<i64> = page1.items.iter().chain(page2.items.iter()).map(|o| o.id).collect();
        all_ids.sort_unstable();
        assert_eq!(all_ids, vec![o1.id, o2.id, o3.id]);

        let by_name = org_list(&db, &OrgListFilter { query: Some("ромаш".into()), ..Default::default() }).unwrap();
        assert_eq!(by_name.items.iter().map(|o| o.id).collect::<Vec<_>>(), vec![o1.id]);
        let by_inn = org_list(&db, &OrgListFilter { query: Some("7707083893".into()), ..Default::default() }).unwrap();
        assert_eq!(by_inn.items.iter().map(|o| o.id).collect::<Vec<_>>(), vec![o1.id]);
        let by_phone = org_list(&db, &OrgListFilter { query: Some("8 (495) 111-22-33".into()), ..Default::default() }).unwrap();
        assert_eq!(by_phone.items.iter().map(|o| o.id).collect::<Vec<_>>(), vec![o1.id]);
        let by_domain = org_list(&db, &OrgListFilter { query: Some("beta.ru".into()), ..Default::default() }).unwrap();
        assert_eq!(by_domain.items.iter().map(|o| o.id).collect::<Vec<_>>(), vec![o2.id]);
        let by_email = org_list(&db, &OrgListFilter { query: Some("office@alpha".into()), ..Default::default() }).unwrap();
        assert_eq!(by_email.items.iter().map(|o| o.id).collect::<Vec<_>>(), vec![o1.id]);
        let by_city = org_list(&db, &OrgListFilter { query: Some("казань".into()), ..Default::default() }).unwrap();
        assert_eq!(by_city.items.iter().map(|o| o.id).collect::<Vec<_>>(), vec![o2.id]);
        let by_region = org_list(&db, &OrgListFilter { query: Some("татарстан".into()), ..Default::default() }).unwrap();
        assert_eq!(by_region.items.iter().map(|o| o.id).collect::<Vec<_>>(), vec![o2.id]);
        let sorted = org_list(&db, &OrgListFilter { sort: Some("inn".into()), ..Default::default() }).unwrap();
        let inns: Vec<&str> = sorted.items.iter().map(|o| o.inn.as_str()).collect();
        let mut sorted_inns = inns.clone();
        sorted_inns.sort_unstable();
        assert_eq!(inns, sorted_inns);
        db.execute("UPDATE organizations SET name=NULL,short_name=NULL WHERE id=?1",[o3.id]).unwrap();
        let by_name=org_list(&db,&OrgListFilter{sort:Some("name".into()),..Default::default()}).unwrap();
        assert_eq!(by_name.items.last().unwrap().id,o3.id);
        let incomplete=org_list(&db,&OrgListFilter{incomplete:Some(true),..Default::default()}).unwrap();
        assert!(incomplete.items.iter().any(|o|o.id==o3.id));
        assert_eq!(incomplete.total,incomplete.items.len() as i64);
        assert!(incomplete.items.iter().all(|o| {
            (o.name.as_deref().unwrap_or("").trim().is_empty() && o.short_name.as_deref().unwrap_or("").trim().is_empty())
                || o.region.as_deref().unwrap_or("").trim().is_empty() || o.manager_name.is_none()
        }));
        archive_organization(&db, o3.id, true).unwrap();
        assert_eq!(org_list(&db, &OrgListFilter::default()).unwrap().total, 2);
        assert_eq!(org_list(&db, &OrgListFilter { archived: Some(true), ..Default::default() }).unwrap().total, 1);

        let cp1 = contact_list(&db, &ContactListFilter { limit: Some(1), ..Default::default() }).unwrap();
        assert_eq!(cp1.total, 2);
        assert_eq!(cp1.items.len(), 1);
        assert_eq!(cp1.next_offset, Some(1));
        let cp2 = contact_list(&db, &ContactListFilter { limit: Some(1), offset: Some(1), ..Default::default() }).unwrap();
        assert_eq!(cp2.items.len(), 1);
        assert_eq!(cp2.next_offset, None);
        assert_eq!(contact_list(&db, &ContactListFilter { query: Some("петров".into()), ..Default::default() }).unwrap().items[0].id, c1.id);
        assert_eq!(contact_list(&db, &ContactListFilter { query: Some("maria@beta".into()), ..Default::default() }).unwrap().items[0].id, c2.id);
        assert_eq!(contact_list(&db, &ContactListFilter { query: Some("+7 999 000-00-01".into()), ..Default::default() }).unwrap().items[0].id, c1.id);
        assert_eq!(contact_list(&db, &ContactListFilter { query: Some("7707083893".into()), ..Default::default() }).unwrap().items[0].id, c1.id);
        assert_eq!(contact_list(&db, &ContactListFilter { organization_id: Some(o2.id), ..Default::default() }).unwrap().items[0].id, c2.id);
        assert_eq!(contact_list(&db, &ContactListFilter { query: Some("бета".into()), ..Default::default() }).unwrap().items[0].id, c2.id);
    }

    #[test]
    fn history_pages_are_paginated_and_match_formatted_addresses() {
        let mut db = memory();
        let account = r#"["imap.example.test",993,"alex"]"#;
        let accounts = vec![MailPageAccount { host: "imap.example.test".into(), port: 993, login: "alex".into() }];
        let org_id = org(&mut db, "7707083893", "ООО Ромашка").id;
        let contact = save_contact(&mut db, None, ContactInput {
            emails: Some(vec!["client@example.test".into()]),
            first_name: Some("Иван".into()), last_name: Some("Клиент".into()),
            organization_ids: Some(vec![org_id]), ..Default::default()
        }).unwrap();
        save_contact(&mut db, None, ContactInput {
            emails: Some(vec!["colleague@example.test".into()]),
            first_name: Some("Пётр".into()), last_name: Some("Коллега".into()),
            organization_ids: Some(vec![org_id]), ..Default::default()
        }).unwrap();

        let seed = |uid: u32, date: i64, address: &str, to: Vec<&str>, cc: Vec<&str>, reply: Vec<&str>| -> i64 {
            let payload = serde_json::json!({
                "account": account, "folder": "INBOX", "validity": 5, "uid": uid, "key": format!("5:{uid}"),
                "sender": "Отправитель", "address": address, "subject": format!("Письмо {uid}"),
                "date": "", "message_id": format!("<{uid}@example.test>"), "unread": false, "starred": false,
                "preview": "preview must be cleared", "to": to, "cc": cc, "reply_to": reply
            });
            db.execute(
                "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',5,?2,?3,?4)",
                params![account, uid, payload.to_string(), date],
            )
            .unwrap();
            db.query_row("SELECT id FROM local_mail WHERE account=?1 AND folder='INBOX' AND validity=5 AND uid=?2", params![account, uid], |r| r.get(0)).unwrap()
        };
        let m1 = seed(1, 100, "client@example.test", vec![], vec![], vec![]);
        let m2 = seed(2, 200, "other@example.test", vec!["Client Name <Client@Example.test>"], vec![], vec![]);
        let m3 = seed(3, 300, "other@example.test", vec![], vec!["Colleague <colleague@example.test>"], vec![]);
        let _m4 = seed(4, 400, "unrelated@example.test", vec!["someone@example.test"], vec![], vec!["reply@example.test"]);

        // Link m1 via legacy organization_messages and m2 via CRM local link.
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('msg1',?1,x'01')", [account]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',5,1,'msg1')", [account]).unwrap();
        db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(?1,'msg1')", [org_id]).unwrap();
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')", params![m2, org_id]).unwrap();
        // m3 belongs to the same organization and is linked through the organization's message table.
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('msg3',?1,x'03')", [account]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',5,3,'msg3')", [account]).unwrap();
        db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(?1,'msg3')", [org_id]).unwrap();

        let org_page1 = organization_history_page(&db, &accounts, org_id, None, 2).unwrap();
        assert_eq!(org_page1.items.len(), 2);
        assert_eq!(org_page1.items[0].header.uid, 3);
        assert_eq!(org_page1.items[1].header.uid, 2);
        assert_eq!(org_page1.items[0].login, "alex");
        assert!(org_page1.items.iter().all(|i| i.header.preview.is_empty()));
        let cursor = org_page1.next_cursor.as_ref().unwrap();
        let org_page2 = organization_history_page(&db, &accounts, org_id, Some(cursor), 2).unwrap();
        assert_eq!(org_page2.items.len(), 1);
        assert_eq!(org_page2.items[0].header.uid, 1);
        assert!(org_page2.next_cursor.is_none());

        let contact_page1 = contact_history_page(&db, &accounts, contact.id, None, 1).unwrap();
        assert_eq!(contact_page1.items.len(), 1);
        assert_eq!(contact_page1.items[0].header.uid, 2);
        let contact_cursor = contact_page1.next_cursor.as_ref().unwrap();
        let contact_page2 = contact_history_page(&db, &accounts, contact.id, Some(contact_cursor), 1).unwrap();
        assert_eq!(contact_page2.items.len(), 1);
        assert_eq!(contact_page2.items[0].header.uid, 1);
        assert!(contact_page2.next_cursor.is_none());
        let all_uids: Vec<u32> = contact_page1.items.iter().chain(contact_page2.items.iter()).map(|i| i.header.uid).collect();
        assert!(!all_uids.contains(&3), "colleague mail belongs to organization history, not contact history");
        assert!(!all_uids.contains(&4), "unrelated message must not appear in contact history");
        assert_eq!(m1 > 0 && m3 > 0, true);

        // A message represented by both CRM and raw-message links counts once.
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')",params![m1,org_id]).unwrap();
        let summary=org_list(&db,&OrgListFilter{sort:Some("messages".into()),..Default::default()}).unwrap();
        assert_eq!(summary.items[0].messages_count,3);
        assert_eq!(summary.items[0].last_mail_at,Some(300));
        assert_eq!(summary.items[0].notes_count,0);
        db.execute("INSERT INTO crm_notes(entity_type,entity_id,body) VALUES('organization',?1,'Test note')",[org_id]).unwrap();
        let with_note=org_list(&db,&OrgListFilter{sort:Some("activity".into()),..Default::default()}).unwrap();
        assert_eq!(with_note.items[0].notes_count,1);
        assert_eq!(summary.items[0].contacts_count,2);
        // Quarantined mail links must not inflate the visible organization count.
        db.execute("INSERT INTO crm_mail_org_quarantine(local_id,organization_id) VALUES(?1,?2)",params![m2,org_id]).unwrap();
        let summary=org_list(&db,&OrgListFilter{sort:Some("contacts".into()),..Default::default()}).unwrap();
        assert_eq!(summary.items[0].messages_count,2);
        assert_eq!(summary.items[0].contacts_count,2);
    }

    #[test]
    fn organization_history_includes_unprocessed_verified_contact_headers() {
        let mut db=memory();
        let account=r#"["imap.example.test",993,"alex"]"#;
        let accounts=vec![MailPageAccount{host:"imap.example.test".into(),port:993,login:"alex".into()}];
        let org_id=org(&mut db,"7707083893","ООО Клиент").id;
        let other_org=org(&mut db,&inn("770708391"),"ООО Другая").id;
        let contact=save_contact(&mut db,None,ContactInput{emails:Some(vec!["client@example.test".into(),"alias@example.test".into()]),organization_ids:Some(vec![org_id]),..Default::default()}).unwrap();
        save_contact(&mut db,None,ContactInput{emails:Some(vec!["colleague@example.test".into()]),organization_ids:Some(vec![org_id]),..Default::default()}).unwrap();
        let shared=save_contact(&mut db,None,ContactInput{emails:Some(vec!["shared@example.test".into()]),organization_ids:Some(vec![org_id]),..Default::default()}).unwrap();
        link_contact_organization(&db,shared.id,other_org).unwrap();
        let seed = |uid: u32, date: i64, address: &str, to: Vec<&str>, cc: Vec<&str>, reply: Vec<&str>| -> i64 {
            let payload = serde_json::json!({
                "account": account, "folder": "INBOX", "validity": 5, "uid": uid, "key": format!("5:{uid}"),
                "sender": "Отправитель", "address": address, "subject": format!("Письмо {uid}"),
                "date": "", "message_id": format!("<{uid}@example.test>"), "unread": false, "starred": false,
                "preview": "preview must be cleared", "to": to, "cc": cc, "reply_to": reply
            });
            db.execute(
                "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',5,?2,?3,?4)",
                params![account, uid, payload.to_string(), date],
            )
            .unwrap();
            db.query_row("SELECT id FROM local_mail WHERE account=?1 AND folder='INBOX' AND validity=5 AND uid=?2", params![account, uid], |r| r.get(0)).unwrap()
        };

        let m1=seed(1,100,"client@example.test",vec![],vec![],vec![]);
        seed(2,200,"other@example.test",vec!["Client <client@example.test>"],vec![],vec![]);
        seed(3,300,"other@example.test",vec![],vec!["colleague@example.test"],vec![]);
        seed(4,400,"unrelated@example.test",vec![],vec![],vec![]);
        seed(5,500,"alias@example.test",vec![],vec![],vec![]);
        seed(6,600,"other@example.test",vec![],vec![],vec!["Client <client@example.test>"]);
        let m7=seed(7,700,"client@example.test",vec![],vec![],vec![]);
        let m8=seed(8,800,"client@example.test",vec![],vec![],vec![]);
        seed(9,900,"shared@example.test",vec![],vec![],vec![]);
        let m10=seed(10,1000,"unrelated@example.test",vec![],vec![],vec![]);
        seed(11,1100,"client@example.test",vec![],vec![],vec![]);
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')",params![m1,org_id]).unwrap();
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')",params![m7,other_org]).unwrap();
        db.execute("INSERT INTO crm_mail_org_quarantine(local_id,organization_id) VALUES(?1,?2)",params![m8,org_id]).unwrap();
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'manual')",params![m10,org_id]).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('conflict',?1,x'01')",[account]).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'INBOX',5,11,'conflict')",[account]).unwrap();
        db.execute("INSERT INTO organization_messages(organization_id,message_id) VALUES(?1,'conflict')",[other_org]).unwrap();
        let mut uids=Vec::new();
        let mut cursor=None;
        loop {
            let page=organization_history_page(&db,&accounts,org_id,cursor.as_ref(),2).unwrap();
            uids.extend(page.items.iter().map(|i|i.header.uid));
            cursor=page.next_cursor;
            if cursor.is_none(){break;}
        }
        assert_eq!(uids,vec![10,6,5,3,2,1],"inherit verified employee mail, deduplicate direct links, respect quarantine and other organizations");
        assert!(organization_history_page(&db,&[],org_id,None,100).unwrap().items.is_empty());
        unlink_contact_organization(&db,contact.id,org_id).unwrap();
        let remaining=organization_history_page(&db,&accounts,org_id,None,100).unwrap();
        assert_eq!(remaining.items.iter().map(|i|i.header.uid).collect::<Vec<_>>(),vec![10,3,1]);
    }

    #[test]
    fn contact_card_exposes_candidates_review_items_and_notes_lifecycle() {
        let mut db = memory();
        let org1 = save_organization(&mut db, None, OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ромашка".into()), domains: Some(vec!["client.ru".into()]), ..Default::default()
        }).unwrap();
        let org2 = save_organization(&mut db, None, OrganizationInput {
            inn: inn("770708380"), name: Some("ООО Другая".into()), domains: Some(vec!["client.ru".into()]), ..Default::default()
        }).unwrap();
        let contact = save_contact(&mut db, None, ContactInput {
            emails: Some(vec!["ivan@client.ru".into()]), first_name: Some("Иван".into()), organization_ids: Some(vec![org1.id]), ..Default::default()
        }).unwrap();
        let card = contact_card(&db, "IVAN@client.ru").unwrap();
        assert_eq!(card.contact.as_ref().map(|c| c.id), Some(contact.id));
        assert_eq!(card.organizations.len(), 1, "only the actual contact relationship is shown as confirmed");
        assert_eq!(card.candidates.len(), 2);
        assert!(card.candidates.iter().any(|c| c.id == org1.id));
        assert!(card.candidates.iter().any(|c| c.id == org2.id));

        // A pending review item referencing another organization makes it available as a candidate.
        let org3 = org(&mut db, &inn("770708391"), "ООО Кандидат");
        db.execute(
            "INSERT INTO crm_review_items(kind,email,organization_id,payload_json,source,confidence,status) VALUES('contact_organization','new@client.ru',?1,'{}','extraction',0.5,'pending')",
            [org3.id],
        )
        .unwrap();
        let new_card = contact_card(&db, "new@client.ru").unwrap();
        assert!(new_card.contact.is_none());
        assert!(new_card.candidates.iter().any(|c| c.id == org3.id));
        assert_eq!(new_card.review_items.len(), 1);
        assert_eq!(new_card.review_items[0]["kind"], "contact_organization");

        // Notes lifecycle and validation.
        let note = add_note(&db, "organization", org1.id, "  Позвонить  ").unwrap();
        assert_eq!(note.body, "Позвонить");
        let updated = update_note(&db, note.id, "Позвонить в понедельник").unwrap();
        assert_eq!(updated.body, "Позвонить в понедельник");
        assert_eq!(organization_detail(&db, org1.id).unwrap().note_items.len(), 1);
        let contact_note = add_note(&db, "contact", contact.id, "Заметка контакта").unwrap();
        assert_eq!(contact_detail(&db, contact.id).unwrap().note_items.len(), 1);
        assert!(add_note(&db, "organization", org1.id, "   ").is_err());
        assert!(add_note(&db, "bad", org1.id, "x").is_err());
        assert!(add_note(&db, "contact", 9999, "x").is_err());
        assert!(update_note(&db, note.id, "").is_err());
        assert!(update_note(&db, 9999, "x").is_err());
        delete_note(&db, note.id).unwrap();
        delete_note(&db, contact_note.id).unwrap();
        assert!(delete_note(&db, note.id).is_err());
        assert!(organization_detail(&db, org1.id).unwrap().note_items.is_empty());
    }
}
