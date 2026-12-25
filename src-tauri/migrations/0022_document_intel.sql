-- Commercial document classification and extraction reuse existing
-- document_extractions/document_blocks/document_cells and sales_* tables.
CREATE UNIQUE INDEX IF NOT EXISTS sales_requests_document ON sales_requests(document_id) WHERE document_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS document_classifications(
 id INTEGER PRIMARY KEY,
 document_id INTEGER NOT NULL UNIQUE REFERENCES documents(id) ON DELETE CASCADE,
 extraction_id INTEGER REFERENCES document_extractions(id) ON DELETE SET NULL,
 kind TEXT NOT NULL CHECK(kind IN ('request','invoice','commercial_offer','contract','specification','unknown')),
 confidence REAL NOT NULL DEFAULT 0 CHECK(confidence BETWEEN 0 AND 1),
 reasons_json TEXT NOT NULL DEFAULT '[]',
 fields_json TEXT NOT NULL DEFAULT '{}',
 status TEXT NOT NULL DEFAULT 'auto' CHECK(status IN ('auto','verified','rejected')),
 fingerprint TEXT NOT NULL,
 version TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS document_classifications_kind ON document_classifications(kind,status);
