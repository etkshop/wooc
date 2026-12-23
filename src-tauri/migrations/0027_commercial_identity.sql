-- Supplier identity on invoice revisions; canonical read-model keeps existing catalog.
ALTER TABLE invoice_revisions ADD COLUMN supplier_inn TEXT;
CREATE INDEX IF NOT EXISTS invoice_sources_revision_message ON invoice_sources(revision_id,message_id);
