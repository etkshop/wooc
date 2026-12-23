CREATE TABLE IF NOT EXISTS counterparty_reports(
 id INTEGER PRIMARY KEY,
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 inn TEXT NOT NULL,
 ogrn TEXT,
 checked_at INTEGER NOT NULL,
 expires_at INTEGER NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('complete','partial','local_only')),
 fingerprint TEXT NOT NULL,
 facts_json TEXT NOT NULL DEFAULT '{}',
 sources_json TEXT NOT NULL DEFAULT '[]',
 analysis_json TEXT NOT NULL DEFAULT '{}',
 report_json TEXT NOT NULL,
 ai_provider TEXT,
 ai_model TEXT,
 web_search_used INTEGER NOT NULL DEFAULT 0 CHECK(web_search_used IN (0,1)),
 created_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS counterparty_reports_org ON counterparty_reports(organization_id, checked_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS counterparty_reports_inn ON counterparty_reports(inn, checked_at DESC);
