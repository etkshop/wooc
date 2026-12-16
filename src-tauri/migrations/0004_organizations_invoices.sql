CREATE TABLE organizations (
 id INTEGER PRIMARY KEY,
 inn TEXT NOT NULL UNIQUE CHECK(length(inn) IN (10,12) AND inn NOT GLOB '*[^0-9]*'),
 name TEXT, ogrn TEXT, address TEXT
);
CREATE TABLE own_organizations (
 organization_id INTEGER PRIMARY KEY REFERENCES organizations(id)
);
CREATE TABLE contacts (
 id INTEGER PRIMARY KEY, email TEXT NOT NULL UNIQUE, name TEXT, phone TEXT
);
CREATE TABLE organization_contacts (
 organization_id INTEGER NOT NULL REFERENCES organizations(id),
 contact_id INTEGER NOT NULL REFERENCES contacts(id),
 PRIMARY KEY(organization_id,contact_id)
);
CREATE TABLE organization_messages (
 organization_id INTEGER NOT NULL REFERENCES organizations(id),
 message_id TEXT NOT NULL REFERENCES mail_messages(id),
 PRIMARY KEY(organization_id,message_id)
);
CREATE TABLE organization_identification (
 id INTEGER PRIMARY KEY,
 message_id TEXT NOT NULL REFERENCES mail_messages(id),
 extraction_id INTEGER REFERENCES document_extractions(id),
 inn TEXT NOT NULL, role TEXT, excerpt TEXT,
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','confirmed','rejected'))
);
CREATE TABLE products (
 id INTEGER PRIMARY KEY,
 supplier_id INTEGER NOT NULL REFERENCES own_organizations(organization_id),
 code TEXT NOT NULL, name TEXT NOT NULL,
 UNIQUE(supplier_id,code)
);
CREATE TABLE invoices (
 id INTEGER PRIMARY KEY,
 supplier_id INTEGER NOT NULL REFERENCES own_organizations(organization_id),
 number TEXT NOT NULL,
 UNIQUE(supplier_id,number)
);
CREATE TABLE invoice_revisions (
 id INTEGER PRIMARY KEY,
 invoice_id INTEGER NOT NULL REFERENCES invoices(id),
 buyer_id INTEGER NOT NULL REFERENCES organizations(id),
 buyer_kpp TEXT, supplier_kpp TEXT,
 invoice_date TEXT NOT NULL,
 content_fingerprint TEXT NOT NULL,
 currency TEXT NOT NULL,
 total_minor INTEGER NOT NULL,
 vat_minor INTEGER,
 UNIQUE(invoice_id,content_fingerprint)
);
CREATE TABLE invoice_items (
 id INTEGER PRIMARY KEY,
 revision_id INTEGER NOT NULL REFERENCES invoice_revisions(id),
 product_id INTEGER REFERENCES products(id),
 ordinal INTEGER NOT NULL,
 code TEXT, name TEXT NOT NULL, quantity TEXT NOT NULL, unit TEXT,
 unit_price TEXT, total_minor INTEGER NOT NULL,
 vat_rate TEXT, vat_minor INTEGER, weight TEXT, volume TEXT,
 UNIQUE(revision_id,ordinal)
);
CREATE TABLE invoice_sources (
 id INTEGER PRIMARY KEY,
 revision_id INTEGER NOT NULL REFERENCES invoice_revisions(id),
 message_id TEXT NOT NULL REFERENCES mail_messages(id),
 attachment_id INTEGER NOT NULL REFERENCES attachments(id),
 sent_at TEXT,
 UNIQUE(revision_id,message_id,attachment_id)
);
CREATE TABLE delivery_terms (
 id INTEGER PRIMARY KEY,
 source_id INTEGER NOT NULL REFERENCES invoice_sources(id),
 item_id INTEGER REFERENCES invoice_items(id),
 original_text TEXT NOT NULL,
 availability TEXT, min_duration INTEGER, max_duration INTEGER,
 duration_unit TEXT, start_condition TEXT
);
CREATE INDEX invoice_revisions_invoice ON invoice_revisions(invoice_id);
CREATE INDEX invoice_sources_message ON invoice_sources(message_id);
CREATE INDEX organization_identification_message ON organization_identification(message_id);
CREATE INDEX organization_contacts_contact ON organization_contacts(contact_id);
