-- Permanent offline archive for important commercial documents.
-- Content is deduplicated by SHA-256 and linked independently from mailbox moves.
CREATE TABLE IF NOT EXISTS document_archive(
 id INTEGER PRIMARY KEY,
 sha256 TEXT NOT NULL UNIQUE,
 filename TEXT NOT NULL,
 mime_type TEXT NOT NULL,
 size INTEGER NOT NULL CHECK(size>=0),
 content BLOB NOT NULL,
 status TEXT NOT NULL DEFAULT 'available' CHECK(status IN ('available','missing')),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 last_verified_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS document_archive_hash ON document_archive(sha256);

CREATE TABLE IF NOT EXISTS document_archive_links(
 id INTEGER PRIMARY KEY,
 archive_id INTEGER NOT NULL REFERENCES document_archive(id) ON DELETE CASCADE,
 message_id TEXT NOT NULL DEFAULT '',
 attachment_id INTEGER,
 document_id INTEGER,
 original_filename TEXT NOT NULL,
 source_account TEXT NOT NULL DEFAULT '',
 source_folder TEXT NOT NULL DEFAULT '',
 source_validity INTEGER,
 source_uid INTEGER,
 linked_at INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(archive_id,message_id,original_filename)
);
CREATE INDEX IF NOT EXISTS document_archive_links_message ON document_archive_links(message_id);
CREATE INDEX IF NOT EXISTS document_archive_links_folder ON document_archive_links(source_account,source_folder);

CREATE TABLE IF NOT EXISTS document_archive_jobs(
 id INTEGER PRIMARY KEY,
 account TEXT NOT NULL,
 folder TEXT NOT NULL,
 validity INTEGER NOT NULL,
 uid INTEGER NOT NULL,
 section TEXT NOT NULL,
 filename TEXT NOT NULL,
 mime_type TEXT NOT NULL,
 encoding TEXT NOT NULL DEFAULT 'base64',
 message_id TEXT NOT NULL DEFAULT '',
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','running','completed','failed')),
 attempts INTEGER NOT NULL DEFAULT 0,
 error TEXT,
 next_attempt_at INTEGER NOT NULL DEFAULT 0,
 updated_at INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(account,folder,validity,uid,section)
);
CREATE INDEX IF NOT EXISTS document_archive_jobs_queue ON document_archive_jobs(status,next_attempt_at);
