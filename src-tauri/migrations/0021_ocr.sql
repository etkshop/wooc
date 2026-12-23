-- Local OCR runs, page-level review and positioned text blocks.
CREATE TABLE IF NOT EXISTS ocr_runs(
 id INTEGER PRIMARY KEY,
 document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
 image_hash TEXT NOT NULL,
 engine TEXT NOT NULL,
 version TEXT NOT NULL,
 language TEXT NOT NULL DEFAULT 'rus+eng',
 status TEXT NOT NULL CHECK(status IN ('pending','running','completed','failed')),
 attempts INTEGER NOT NULL DEFAULT 0,
 error TEXT,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch()),
 UNIQUE(document_id,image_hash,engine,version,language)
);
CREATE INDEX IF NOT EXISTS ocr_runs_document ON ocr_runs(document_id,status);
CREATE INDEX IF NOT EXISTS ocr_runs_queue ON ocr_runs(status,updated_at);

CREATE TABLE IF NOT EXISTS ocr_pages(
 id INTEGER PRIMARY KEY,
 run_id INTEGER NOT NULL REFERENCES ocr_runs(id) ON DELETE CASCADE,
 page_number INTEGER NOT NULL CHECK(page_number>=1),
 rotation INTEGER NOT NULL DEFAULT 0,
 width INTEGER,
 height INTEGER,
 confidence REAL,
 status TEXT NOT NULL DEFAULT 'auto' CHECK(status IN ('auto','verified','rejected')),
 text TEXT NOT NULL DEFAULT '',
 UNIQUE(run_id,page_number)
);
CREATE INDEX IF NOT EXISTS ocr_pages_run ON ocr_pages(run_id,page_number);

CREATE TABLE IF NOT EXISTS ocr_blocks(
 id INTEGER PRIMARY KEY,
 page_id INTEGER NOT NULL REFERENCES ocr_pages(id) ON DELETE CASCADE,
 block_index INTEGER NOT NULL,
 text TEXT NOT NULL,
 confidence REAL,
 bbox_json TEXT NOT NULL DEFAULT '[]',
 UNIQUE(page_id,block_index)
);

CREATE TABLE IF NOT EXISTS ocr_edits(
 id INTEGER PRIMARY KEY,
 page_id INTEGER NOT NULL REFERENCES ocr_pages(id) ON DELETE CASCADE,
 original_text TEXT NOT NULL,
 edited_text TEXT NOT NULL,
 status TEXT NOT NULL,
 edited_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS ocr_edits_page ON ocr_edits(page_id,edited_at);
CREATE TRIGGER IF NOT EXISTS client_resolution_ocr_completed AFTER UPDATE OF status ON ocr_runs
WHEN NEW.status='completed'
BEGIN
 DELETE FROM client_resolution_checked WHERE message_id IN (
  SELECT a.message_id FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=NEW.document_id);
END;
