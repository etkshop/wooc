-- Stage 3 local workspace features. Destructive mail operations remain intentionally absent.
CREATE TABLE IF NOT EXISTS labels(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 name TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK(length(trim(name)) BETWEEN 1 AND 80),
 color TEXT NOT NULL DEFAULT '#5271ff' CHECK(length(color) BETWEEN 4 AND 9),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE TABLE IF NOT EXISTS mail_labels(
 mail_id INTEGER NOT NULL REFERENCES local_mail(id) ON DELETE CASCADE,
 label_id INTEGER NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(mail_id,label_id)
);
CREATE INDEX IF NOT EXISTS mail_labels_label ON mail_labels(label_id,mail_id);
CREATE INDEX IF NOT EXISTS mail_labels_mail ON mail_labels(mail_id);

CREATE TABLE IF NOT EXISTS mail_rules(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 120),
 enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
 priority INTEGER NOT NULL DEFAULT 100,
 stop INTEGER NOT NULL DEFAULT 0 CHECK(stop IN (0,1)),
 match_mode TEXT NOT NULL DEFAULT 'all' CHECK(match_mode IN ('all','any')),
 conditions TEXT NOT NULL DEFAULT '[]',
 actions TEXT NOT NULL DEFAULT '[]',
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS mail_rules_order ON mail_rules(enabled,priority,id);
CREATE TABLE IF NOT EXISTS mail_rule_runs(
 mail_id INTEGER NOT NULL REFERENCES local_mail(id) ON DELETE CASCADE,
 rule_id INTEGER NOT NULL REFERENCES mail_rules(id) ON DELETE CASCADE,
 applied_at INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(mail_id,rule_id)
);
CREATE TABLE IF NOT EXISTS mail_rule_pending(
 mail_id INTEGER PRIMARY KEY REFERENCES local_mail(id) ON DELETE CASCADE,
 discovered_at INTEGER NOT NULL DEFAULT(unixepoch())
);

CREATE TABLE IF NOT EXISTS templates(
 id TEXT PRIMARY KEY NOT NULL,
 name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 120),
 subject TEXT NOT NULL DEFAULT '',
 body_text TEXT NOT NULL DEFAULT '',
 body_html TEXT NOT NULL DEFAULT '',
 category TEXT NOT NULL DEFAULT '',
 favorite INTEGER NOT NULL DEFAULT 0 CHECK(favorite IN (0,1)),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS templates_category ON templates(category,name);

CREATE TABLE IF NOT EXISTS signatures(
 id TEXT PRIMARY KEY NOT NULL,
 account TEXT NOT NULL,
 name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 120),
 body_html TEXT NOT NULL DEFAULT '',
 body_text TEXT NOT NULL DEFAULT '',
 is_default_new INTEGER NOT NULL DEFAULT 0 CHECK(is_default_new IN (0,1)),
 is_default_reply INTEGER NOT NULL DEFAULT 0 CHECK(is_default_reply IN (0,1)),
 is_default_forward INTEGER NOT NULL DEFAULT 0 CHECK(is_default_forward IN (0,1)),
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE INDEX IF NOT EXISTS signatures_account ON signatures(account,name);
CREATE TABLE IF NOT EXISTS quick_replies(
 id TEXT PRIMARY KEY NOT NULL,
 title TEXT NOT NULL,
 body_text TEXT NOT NULL DEFAULT '',
 body_html TEXT NOT NULL DEFAULT '',
 shortcut TEXT,
 created_at INTEGER NOT NULL DEFAULT(unixepoch()),
 updated_at INTEGER NOT NULL DEFAULT(unixepoch())
);
INSERT OR IGNORE INTO storage_migrations(version) VALUES(18);
