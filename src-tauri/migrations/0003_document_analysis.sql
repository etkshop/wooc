CREATE TABLE documents (
 id INTEGER PRIMARY KEY,
 attachment_id INTEGER NOT NULL UNIQUE REFERENCES attachments(id),
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE document_extractions (
 id INTEGER PRIMARY KEY,
 document_id INTEGER NOT NULL REFERENCES documents(id),
 extractor TEXT NOT NULL,
 version TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('pending','running','completed','failed')),
 error TEXT,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX document_extractions_document ON document_extractions(document_id);
CREATE TABLE document_blocks (
 id INTEGER PRIMARY KEY,
 extraction_id INTEGER NOT NULL REFERENCES document_extractions(id),
 ordinal INTEGER NOT NULL,
 kind TEXT NOT NULL,
 text TEXT NOT NULL,
 locator_json TEXT NOT NULL DEFAULT '{}',
 UNIQUE(extraction_id,ordinal)
);
CREATE TABLE document_tables (
 id INTEGER PRIMARY KEY,
 extraction_id INTEGER NOT NULL REFERENCES document_extractions(id),
 ordinal INTEGER NOT NULL,
 title TEXT,
 locator_json TEXT NOT NULL DEFAULT '{}',
 UNIQUE(extraction_id,ordinal)
);
CREATE TABLE document_cells (
 id INTEGER PRIMARY KEY,
 table_id INTEGER NOT NULL REFERENCES document_tables(id),
 row_index INTEGER NOT NULL CHECK(row_index>=1),
 column_index INTEGER NOT NULL CHECK(column_index>=1),
 raw_text TEXT,
 value_json TEXT,
 formula TEXT,
 UNIQUE(table_id,row_index,column_index)
);
INSERT OR IGNORE INTO documents(attachment_id) SELECT id FROM attachments;
CREATE TRIGGER attachments_register_document AFTER INSERT ON attachments BEGIN
 INSERT OR IGNORE INTO documents(attachment_id) VALUES(NEW.id);
END;
CREATE TABLE analysis_runs (
 id INTEGER PRIMARY KEY,
 message_id TEXT NOT NULL REFERENCES mail_messages(id),
 provider TEXT NOT NULL,
 model TEXT NOT NULL,
 prompt_version TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('pending','running','completed','failed')),
 input_json TEXT,
 result_json TEXT,
 error TEXT,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX analysis_runs_message ON analysis_runs(message_id);
CREATE TABLE sales_requests (
 id INTEGER PRIMARY KEY,
 analysis_run_id INTEGER REFERENCES analysis_runs(id),
 status TEXT NOT NULL DEFAULT 'draft',
 customer_name TEXT,
 external_number TEXT,
 requested_delivery_date TEXT,
 comment TEXT,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE sales_request_items (
 id INTEGER PRIMARY KEY,
 request_id INTEGER NOT NULL REFERENCES sales_requests(id),
 ordinal INTEGER NOT NULL,
 raw_description TEXT,
 name TEXT,
 article TEXT,
 manufacturer TEXT,
 quantity TEXT,
 unit TEXT,
 attributes_json TEXT,
 confidence REAL CHECK(confidence BETWEEN 0 AND 1),
 UNIQUE(request_id,ordinal)
);
CREATE TABLE sales_request_sources (
 id INTEGER PRIMARY KEY,
 request_id INTEGER NOT NULL REFERENCES sales_requests(id),
 message_id TEXT NOT NULL REFERENCES mail_messages(id),
 extraction_id INTEGER REFERENCES document_extractions(id)
);
CREATE INDEX sales_request_sources_request ON sales_request_sources(request_id);
CREATE TABLE sales_item_evidence (
 id INTEGER PRIMARY KEY,
 item_id INTEGER NOT NULL REFERENCES sales_request_items(id),
 field TEXT NOT NULL,
 source_id INTEGER NOT NULL REFERENCES sales_request_sources(id),
 block_id INTEGER REFERENCES document_blocks(id),
 cell_id INTEGER REFERENCES document_cells(id),
 excerpt TEXT,
 CHECK(block_id IS NULL OR cell_id IS NULL)
);
CREATE INDEX sales_item_evidence_item ON sales_item_evidence(item_id);
CREATE TABLE sales_request_revisions (
 id INTEGER PRIMARY KEY,
 request_id INTEGER NOT NULL REFERENCES sales_requests(id),
 snapshot_json TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX sales_request_revisions_request ON sales_request_revisions(request_id);
