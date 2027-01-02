-- Manual overrides for extracted commercial fields/items and classification status.
CREATE TABLE IF NOT EXISTS sales_manual_edits(
 id INTEGER PRIMARY KEY,
 document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
 entity TEXT NOT NULL CHECK(entity IN ('classification','field','item')),
 target_key TEXT NOT NULL,
 value_json TEXT NOT NULL,
 original_json TEXT,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(document_id,entity,target_key)
);
CREATE INDEX IF NOT EXISTS sales_manual_edits_document ON sales_manual_edits(document_id,entity);
