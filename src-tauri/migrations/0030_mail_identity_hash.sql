-- 0030: compact SHA-256 identity index instead of UNIQUE(account, raw) over the full EML blob.
-- The table rebuild itself is executed by mail_identity::migrate, because content_hash is
-- computed per row in Rust without loading the whole archive into memory.
CREATE INDEX IF NOT EXISTS mail_messages_identity ON mail_messages(account, content_hash);

-- Recreate triggers that belonged to mail_messages before the table rebuild.
CREATE TRIGGER IF NOT EXISTS crm_mail_message_insert AFTER INSERT ON mail_messages
BEGIN
 INSERT OR IGNORE INTO crm_extraction_queue(message_id) VALUES(NEW.id);
END;
CREATE TRIGGER IF NOT EXISTS crm_mail_message_raw_update AFTER UPDATE OF raw ON mail_messages
BEGIN
 UPDATE crm_extraction_queue SET fingerprint='',status='pending',error=NULL,updated_at=unixepoch() WHERE message_id=NEW.id AND NEW.raw IS NOT OLD.raw;
END;

-- Keep content_hash in sync for direct writes that do not provide a hash.
CREATE TRIGGER IF NOT EXISTS mail_messages_hash_insert AFTER INSERT ON mail_messages
WHEN NEW.content_hash = ''
BEGIN
  UPDATE mail_messages SET content_hash = barabachka_sha256(raw) WHERE id = NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS mail_messages_hash_update AFTER UPDATE OF raw ON mail_messages
BEGIN
  UPDATE mail_messages SET content_hash = barabachka_sha256(NEW.raw) WHERE id = NEW.id;
END;
