CREATE TABLE IF NOT EXISTS control_cases(
 case_key TEXT PRIMARY KEY,
 status TEXT NOT NULL CHECK(status IN ('active','done','snoozed')),
 snoozed_until INTEGER,
 event_fingerprint TEXT NOT NULL,
 note TEXT,
 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS control_link_decisions(
 case_key TEXT NOT NULL,
 target_type TEXT NOT NULL CHECK(target_type IN ('organization')),
 target_key TEXT NOT NULL,
 decision TEXT NOT NULL CHECK(decision IN ('confirmed','rejected')),
 note TEXT,
 updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
 PRIMARY KEY(case_key,target_type,target_key)
);
CREATE INDEX IF NOT EXISTS control_cases_status ON control_cases(status,snoozed_until);
