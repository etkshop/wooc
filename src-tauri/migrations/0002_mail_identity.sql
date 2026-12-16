CREATE TABLE IF NOT EXISTS mail_messages (
 id TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
 account TEXT NOT NULL, raw BLOB NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()),
 UNIQUE(account,raw)
);
CREATE TABLE IF NOT EXISTS mail_locations (
 account TEXT NOT NULL, folder TEXT NOT NULL, validity INTEGER NOT NULL, uid INTEGER NOT NULL,
 message_id TEXT NOT NULL REFERENCES mail_messages(id),
 PRIMARY KEY(account,folder,validity,uid)
);
CREATE INDEX IF NOT EXISTS mail_locations_message ON mail_locations(message_id);
CREATE TABLE IF NOT EXISTS attachments (
 id INTEGER PRIMARY KEY, message_id TEXT NOT NULL REFERENCES mail_messages(id),
 part_path TEXT NOT NULL, filename TEXT NOT NULL, mime_type TEXT NOT NULL,
 content BLOB NOT NULL, UNIQUE(message_id,part_path)
);
CREATE TABLE IF NOT EXISTS processing_jobs (
 id INTEGER PRIMARY KEY, message_id TEXT NOT NULL REFERENCES mail_messages(id),
 kind TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1,
 status TEXT NOT NULL DEFAULT 'pending', attempts INTEGER NOT NULL DEFAULT 0,
 error TEXT, UNIQUE(message_id,kind,version)
);
INSERT OR IGNORE INTO mail_messages(account,raw) SELECT account,raw FROM raw_messages;
INSERT OR IGNORE INTO mail_locations(account,folder,validity,uid,message_id)
 SELECT r.account,r.folder,r.validity,r.uid,m.id FROM raw_messages r JOIN mail_messages m ON m.account=r.account AND m.raw=r.raw;
INSERT OR IGNORE INTO processing_jobs(message_id,kind) SELECT id,'mime' FROM mail_messages;
