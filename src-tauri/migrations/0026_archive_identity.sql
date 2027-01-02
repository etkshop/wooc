-- MIME part identity for archive links and integrity verification.
ALTER TABLE document_archive_links ADD COLUMN source_section TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS document_archive_links_identity ON document_archive_links(source_account,source_folder,source_validity,source_uid,source_section);
