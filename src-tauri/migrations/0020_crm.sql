-- Stage 4 CRM. Additive migration: organizations/contacts IDs, mail links and user settings are preserved.
CREATE TABLE IF NOT EXISTS crm_managers(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 160),
 email TEXT,
 phone TEXT,
 note TEXT NOT NULL DEFAULT '',
 active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0,1)),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS crm_managers_name ON crm_managers(name COLLATE NOCASE);

ALTER TABLE organizations ADD COLUMN short_name TEXT;
ALTER TABLE organizations ADD COLUMN kpp TEXT;
ALTER TABLE organizations ADD COLUMN legal_address TEXT;
ALTER TABLE organizations ADD COLUMN actual_address TEXT;
ALTER TABLE organizations ADD COLUMN region TEXT;
ALTER TABLE organizations ADD COLUMN city TEXT;
ALTER TABLE organizations ADD COLUMN federal_district TEXT;
ALTER TABLE organizations ADD COLUMN website TEXT;
ALTER TABLE organizations ADD COLUMN service_region TEXT;
ALTER TABLE organizations ADD COLUMN notes TEXT;
ALTER TABLE organizations ADD COLUMN manager_id INTEGER REFERENCES crm_managers(id) ON DELETE SET NULL;
ALTER TABLE organizations ADD COLUMN source TEXT NOT NULL DEFAULT 'legacy';
ALTER TABLE organizations ADD COLUMN data_updated_at INTEGER;
ALTER TABLE organizations ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE organizations ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE organizations ADD COLUMN archived_at INTEGER;
ALTER TABLE organizations ADD COLUMN merged_into_id INTEGER REFERENCES organizations(id);
UPDATE organizations SET
 legal_address=coalesce(legal_address,address),
 created_at=coalesce(nullif(created_at,0),unixepoch()),
 updated_at=coalesce(nullif(updated_at,0),unixepoch());

ALTER TABLE contacts ADD COLUMN first_name TEXT;
ALTER TABLE contacts ADD COLUMN last_name TEXT;
ALTER TABLE contacts ADD COLUMN middle_name TEXT;
ALTER TABLE contacts ADD COLUMN position TEXT;
ALTER TABLE contacts ADD COLUMN department TEXT;
ALTER TABLE contacts ADD COLUMN notes TEXT;
ALTER TABLE contacts ADD COLUMN source TEXT NOT NULL DEFAULT 'legacy';
ALTER TABLE contacts ADD COLUMN data_updated_at INTEGER;
ALTER TABLE contacts ADD COLUMN last_interaction_at INTEGER;
ALTER TABLE contacts ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE contacts ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE contacts ADD COLUMN archived_at INTEGER;
ALTER TABLE contacts ADD COLUMN merged_into_id INTEGER REFERENCES contacts(id);
ALTER TABLE contacts ADD COLUMN phone_normalized TEXT;
UPDATE contacts SET
 created_at=coalesce(nullif(created_at,0),unixepoch()),
 updated_at=coalesce(nullif(updated_at,0),unixepoch());

CREATE TRIGGER IF NOT EXISTS crm_organizations_defaults AFTER INSERT ON organizations
WHEN NEW.created_at=0 OR NEW.updated_at=0
BEGIN
 UPDATE organizations SET
  created_at=iif(created_at=0,unixepoch(),created_at),
  updated_at=iif(updated_at=0,unixepoch(),updated_at)
 WHERE id=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS crm_contacts_defaults AFTER INSERT ON contacts
WHEN NEW.created_at=0 OR NEW.updated_at=0
BEGIN
 UPDATE contacts SET
  created_at=iif(created_at=0,unixepoch(),created_at),
  updated_at=iif(updated_at=0,unixepoch(),updated_at)
 WHERE id=NEW.id;
END;

CREATE TABLE IF NOT EXISTS crm_organization_branches(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 kpp TEXT,
 name TEXT,
 address TEXT,
 region TEXT,
 city TEXT,
 source TEXT NOT NULL DEFAULT 'manual',
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS crm_branches_org ON crm_organization_branches(organization_id);
CREATE INDEX IF NOT EXISTS crm_branches_kpp ON crm_organization_branches(kpp);
CREATE UNIQUE INDEX IF NOT EXISTS crm_branches_unique ON crm_organization_branches(organization_id,coalesce(kpp,''),barabachka_lower(coalesce(name,'')));

CREATE TABLE IF NOT EXISTS crm_organization_phones(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 phone TEXT NOT NULL,
 normalized TEXT NOT NULL,
 ext TEXT,
 label TEXT NOT NULL DEFAULT '',
 source TEXT NOT NULL DEFAULT 'manual',
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE UNIQUE INDEX IF NOT EXISTS crm_org_phones_unique ON crm_organization_phones(organization_id,normalized,coalesce(ext,''));
CREATE INDEX IF NOT EXISTS crm_org_phones_norm ON crm_organization_phones(normalized);
CREATE INDEX IF NOT EXISTS crm_org_phones_org ON crm_organization_phones(organization_id);

CREATE TABLE IF NOT EXISTS crm_organization_emails(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 email TEXT NOT NULL,
 normalized TEXT NOT NULL,
 source TEXT NOT NULL DEFAULT 'manual',
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(organization_id,normalized)
);
CREATE INDEX IF NOT EXISTS crm_org_emails_norm ON crm_organization_emails(normalized);

CREATE TABLE IF NOT EXISTS crm_organization_domains(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 domain TEXT NOT NULL,
 source TEXT NOT NULL DEFAULT 'manual',
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(organization_id,domain)
);
CREATE INDEX IF NOT EXISTS crm_org_domains_domain ON crm_organization_domains(domain);

CREATE TABLE IF NOT EXISTS crm_contact_emails(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 contact_id INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
 email TEXT NOT NULL,
 normalized TEXT NOT NULL,
 is_primary INTEGER NOT NULL DEFAULT 0 CHECK(is_primary IN (0,1)),
 source TEXT NOT NULL DEFAULT 'manual',
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(contact_id,normalized)
);
CREATE INDEX IF NOT EXISTS crm_contact_emails_norm ON crm_contact_emails(normalized);
CREATE INDEX IF NOT EXISTS crm_contact_emails_contact ON crm_contact_emails(contact_id);

CREATE TABLE IF NOT EXISTS crm_contact_phones(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 contact_id INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
 phone TEXT NOT NULL,
 normalized TEXT NOT NULL,
 ext TEXT,
 label TEXT NOT NULL DEFAULT '',
 source TEXT NOT NULL DEFAULT 'manual',
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE UNIQUE INDEX IF NOT EXISTS crm_contact_phones_unique ON crm_contact_phones(contact_id,normalized,coalesce(ext,''));
CREATE INDEX IF NOT EXISTS crm_contact_phones_norm ON crm_contact_phones(normalized);
CREATE INDEX IF NOT EXISTS crm_contact_phones_contact ON crm_contact_phones(contact_id);

CREATE TABLE IF NOT EXISTS crm_notes(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 entity_type TEXT NOT NULL CHECK(entity_type IN ('organization','contact')),
 entity_id INTEGER NOT NULL,
 body TEXT NOT NULL CHECK(length(trim(body))>0),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS crm_notes_entity ON crm_notes(entity_type,entity_id,updated_at DESC);

CREATE TABLE IF NOT EXISTS crm_review_items(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 kind TEXT NOT NULL,
 entity_type TEXT,
 entity_id INTEGER,
 email TEXT,
 inn TEXT,
 kpp TEXT,
 organization_id INTEGER REFERENCES organizations(id) ON DELETE SET NULL,
 contact_id INTEGER REFERENCES contacts(id) ON DELETE SET NULL,
 message_id TEXT REFERENCES mail_messages(id) ON DELETE SET NULL,
 local_id INTEGER REFERENCES local_mail(id) ON DELETE SET NULL,
 payload_json TEXT NOT NULL DEFAULT '{}',
 source TEXT NOT NULL DEFAULT 'extraction',
 confidence REAL NOT NULL DEFAULT 0.5 CHECK(confidence BETWEEN 0 AND 1),
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','confirmed','rejected')),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 resolved_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS crm_review_unique ON crm_review_items(
 kind,coalesce(email,''),coalesce(inn,''),coalesce(kpp,''),coalesce(organization_id,0),coalesce(contact_id,0));
CREATE INDEX IF NOT EXISTS crm_review_status ON crm_review_items(status,created_at DESC);
CREATE INDEX IF NOT EXISTS crm_review_org ON crm_review_items(organization_id);
CREATE INDEX IF NOT EXISTS crm_review_contact ON crm_review_items(contact_id);

CREATE TABLE IF NOT EXISTS crm_merge_log(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 entity_type TEXT NOT NULL CHECK(entity_type IN ('organization','contact')),
 source_id INTEGER NOT NULL,
 target_id INTEGER NOT NULL,
 details_json TEXT NOT NULL DEFAULT '{}',
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS crm_merge_log_created ON crm_merge_log(created_at DESC);

-- Aggregated extraction proposals: one pending row per candidate entity, never per message.
CREATE TABLE IF NOT EXISTS crm_extract_proposals(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 kind TEXT NOT NULL CHECK(kind IN ('organization','contact')),
 email TEXT,
 normalized_email TEXT NOT NULL DEFAULT '',
 name TEXT,
 first_name TEXT,
 last_name TEXT,
 middle_name TEXT,
 position TEXT,
 phone TEXT,
 normalized_phone TEXT,
 inn TEXT NOT NULL DEFAULT '',
 kpp TEXT NOT NULL DEFAULT '',
 ogrn TEXT,
 company TEXT,
 domain TEXT,
 website TEXT,
 address TEXT,
 region TEXT,
 city TEXT,
 source TEXT NOT NULL DEFAULT 'header',
 confidence REAL NOT NULL DEFAULT 0.5 CHECK(confidence BETWEEN 0 AND 1),
 samples INTEGER NOT NULL DEFAULT 1,
 payload_json TEXT NOT NULL DEFAULT '{}',
 last_message_id TEXT REFERENCES mail_messages(id) ON DELETE SET NULL,
 last_local_id INTEGER REFERENCES local_mail(id) ON DELETE SET NULL,
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','confirmed','rejected','auto')),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE UNIQUE INDEX IF NOT EXISTS crm_proposals_contact_unique ON crm_extract_proposals(normalized_email) WHERE kind='contact';
CREATE UNIQUE INDEX IF NOT EXISTS crm_proposals_org_unique ON crm_extract_proposals(inn,kpp) WHERE kind='organization';
CREATE INDEX IF NOT EXISTS crm_proposals_status ON crm_extract_proposals(status,kind,created_at);
CREATE INDEX IF NOT EXISTS crm_proposals_source ON crm_extract_proposals(kind,domain);

CREATE TABLE IF NOT EXISTS crm_extraction_queue(
 message_id TEXT PRIMARY KEY REFERENCES mail_messages(id) ON DELETE CASCADE,
 fingerprint TEXT NOT NULL DEFAULT '',
 algorithm_version INTEGER NOT NULL DEFAULT 1,
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','done','failed')),
 attempts INTEGER NOT NULL DEFAULT 0,
 error TEXT,
 updated_at INTEGER NOT NULL DEFAULT(unixepoch()),
 processed_at INTEGER
);
CREATE INDEX IF NOT EXISTS crm_extraction_queue_status ON crm_extraction_queue(status,updated_at);

CREATE TABLE IF NOT EXISTS crm_header_queue(
 local_id INTEGER PRIMARY KEY REFERENCES local_mail(id) ON DELETE CASCADE,
 fingerprint TEXT NOT NULL DEFAULT '',
 algorithm_version INTEGER NOT NULL DEFAULT 1,
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','done','failed')),
 attempts INTEGER NOT NULL DEFAULT 0,
 error TEXT,
 updated_at INTEGER NOT NULL DEFAULT(unixepoch()),
 processed_at INTEGER
);
CREATE INDEX IF NOT EXISTS crm_header_queue_status ON crm_header_queue(status,updated_at);

-- Side link for header-only local messages (no retained raw MIME row).
CREATE TABLE IF NOT EXISTS crm_local_organizations(
 local_id INTEGER NOT NULL REFERENCES local_mail(id) ON DELETE CASCADE,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 source TEXT NOT NULL DEFAULT 'extraction',
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(local_id,organization_id)
);
CREATE INDEX IF NOT EXISTS crm_local_organizations_org ON crm_local_organizations(organization_id,local_id);

CREATE TABLE IF NOT EXISTS crm_dadata_cache(
 cache_key TEXT PRIMARY KEY,
 endpoint TEXT NOT NULL,
 payload_json TEXT NOT NULL,
 fetched_at INTEGER NOT NULL,
 expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS crm_dadata_cache_expires ON crm_dadata_cache(expires_at);

CREATE TABLE IF NOT EXISTS crm_field_sources(
 entity_type TEXT NOT NULL CHECK(entity_type IN ('organization','contact')),
 entity_id INTEGER NOT NULL,
 field TEXT NOT NULL,
 source TEXT NOT NULL,
 confidence REAL NOT NULL DEFAULT 1.0 CHECK(confidence BETWEEN 0 AND 1),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(entity_type,entity_id,field)
);

CREATE TABLE IF NOT EXISTS crm_assignment_rules(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 140),
 enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
 priority INTEGER NOT NULL DEFAULT 100,
 kind TEXT NOT NULL CHECK(kind IN ('organization','territory')),
 organization_id INTEGER REFERENCES organizations(id) ON DELETE CASCADE,
 region TEXT,
 federal_district TEXT,
 city TEXT,
 manager_id INTEGER NOT NULL REFERENCES crm_managers(id) ON DELETE CASCADE,
 auto_move INTEGER NOT NULL DEFAULT 0 CHECK(auto_move IN (0,1)),
 target_folder TEXT,
 auto_move_baseline_id INTEGER NOT NULL DEFAULT 0,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS crm_assignment_rules_order ON crm_assignment_rules(enabled,priority,id);

CREATE TABLE IF NOT EXISTS crm_assignment_exclusions(
 organization_id INTEGER PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
 reason TEXT NOT NULL DEFAULT '',
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);

CREATE TABLE IF NOT EXISTS crm_assignment_state(
 local_mail_id INTEGER PRIMARY KEY REFERENCES local_mail(id) ON DELETE CASCADE,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 manager_id INTEGER REFERENCES crm_managers(id) ON DELETE SET NULL,
 rule_id INTEGER REFERENCES crm_assignment_rules(id) ON DELETE SET NULL,
 label_id INTEGER REFERENCES labels(id) ON DELETE SET NULL,
 source TEXT NOT NULL DEFAULT 'rule' CHECK(source IN ('manual','organization','territory')),
 moved_at INTEGER,
 moved_folder TEXT,
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS crm_assignment_state_org ON crm_assignment_state(organization_id);
CREATE INDEX IF NOT EXISTS crm_assignment_state_manager ON crm_assignment_state(manager_id);

CREATE TABLE IF NOT EXISTS crm_assignment_pending(
 local_mail_id INTEGER PRIMARY KEY REFERENCES local_mail(id) ON DELETE CASCADE,
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);

CREATE INDEX IF NOT EXISTS organizations_archived_idx ON organizations(archived_at);
CREATE INDEX IF NOT EXISTS organizations_region_idx ON organizations(region COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS organizations_city_idx ON organizations(city COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS organizations_manager_idx ON organizations(manager_id);
CREATE INDEX IF NOT EXISTS organizations_name_idx ON organizations(barabachka_lower(coalesce(name,'')));
CREATE INDEX IF NOT EXISTS contacts_email_norm_idx ON contacts(email COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS contacts_phone_norm_idx ON contacts(phone_normalized);
CREATE INDEX IF NOT EXISTS contacts_name_idx ON contacts(barabachka_lower(coalesce(last_name,'')),barabachka_lower(coalesce(first_name,'')));
CREATE INDEX IF NOT EXISTS contacts_archived_idx ON contacts(archived_at);
CREATE INDEX IF NOT EXISTS organization_identification_inn ON organization_identification(inn);

-- Legacy inserts/updates keep the normalized email mirror in sync.
CREATE TRIGGER IF NOT EXISTS crm_contact_email_insert AFTER INSERT ON contacts
WHEN trim(coalesce(NEW.email,''))<>''
BEGIN
 INSERT OR IGNORE INTO crm_contact_emails(contact_id,email,normalized,is_primary,source)
 VALUES(NEW.id,lower(trim(NEW.email)),lower(trim(NEW.email)),1,'legacy');
END;
CREATE TRIGGER IF NOT EXISTS crm_contact_email_update AFTER UPDATE OF email ON contacts
WHEN trim(coalesce(NEW.email,''))<>'' AND lower(trim(OLD.email))<>lower(trim(NEW.email))
BEGIN
 UPDATE crm_contact_emails SET is_primary=0 WHERE contact_id=NEW.id AND normalized=lower(trim(OLD.email));
 INSERT INTO crm_contact_emails(contact_id,email,normalized,is_primary,source)
 VALUES(NEW.id,lower(trim(NEW.email)),lower(trim(NEW.email)),1,'legacy')
 ON CONFLICT(contact_id,normalized) DO UPDATE SET is_primary=1,email=excluded.email;
END;

-- Backfill queues for available local content; content itself is processed incrementally by the low-priority worker.
INSERT OR IGNORE INTO crm_extraction_queue(message_id) SELECT id FROM mail_messages;
INSERT OR IGNORE INTO crm_header_queue(local_id) SELECT id FROM local_mail;

CREATE TRIGGER IF NOT EXISTS crm_mail_message_insert AFTER INSERT ON mail_messages
BEGIN
 INSERT OR IGNORE INTO crm_extraction_queue(message_id) VALUES(NEW.id);
END;
CREATE TRIGGER IF NOT EXISTS crm_mail_message_raw_update AFTER UPDATE OF raw ON mail_messages
BEGIN
 UPDATE crm_extraction_queue SET fingerprint='',status='pending',error=NULL,updated_at=unixepoch() WHERE message_id=NEW.id AND NEW.raw IS NOT OLD.raw;
END;
CREATE TRIGGER IF NOT EXISTS crm_local_mail_insert AFTER INSERT ON local_mail
BEGIN
 INSERT OR IGNORE INTO crm_header_queue(local_id) VALUES(NEW.id);
END;
UPDATE crm_header_queue SET status='pending',fingerprint='' WHERE local_id IN (SELECT id FROM local_mail);
CREATE TRIGGER IF NOT EXISTS crm_headers_crm_update AFTER UPDATE OF payload ON headers
WHEN json_extract(OLD.payload,'$.address') IS NOT json_extract(NEW.payload,'$.address')
 OR json_extract(OLD.payload,'$.sender') IS NOT json_extract(NEW.payload,'$.sender')
 OR json_extract(OLD.payload,'$.to') IS NOT json_extract(NEW.payload,'$.to')
 OR json_extract(OLD.payload,'$.cc') IS NOT json_extract(NEW.payload,'$.cc')
 OR json_extract(OLD.payload,'$.reply_to') IS NOT json_extract(NEW.payload,'$.reply_to')
 OR json_extract(OLD.payload,'$.date') IS NOT json_extract(NEW.payload,'$.date')
BEGIN
 UPDATE crm_header_queue SET fingerprint='',status='pending',error=NULL,updated_at=unixepoch()
 WHERE local_id IN (SELECT id FROM local_mail WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
END;

-- Stage 4.2: a body arriving/changing after the header was processed re-queues that local message.
CREATE TRIGGER IF NOT EXISTS crm_bodies_crm_insert AFTER INSERT ON bodies
BEGIN
 UPDATE crm_header_queue SET fingerprint='',status='pending',error=NULL,updated_at=unixepoch()
 WHERE local_id IN (SELECT id FROM local_mail WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
END;
CREATE TRIGGER IF NOT EXISTS crm_bodies_crm_update AFTER UPDATE OF payload ON bodies
WHEN NEW.payload IS NOT OLD.payload
BEGIN
 UPDATE crm_header_queue SET fingerprint='',status='pending',error=NULL,updated_at=unixepoch()
 WHERE local_id IN (SELECT id FROM local_mail WHERE account=NEW.account AND folder=NEW.folder AND validity=NEW.validity AND uid=NEW.uid);
END;
