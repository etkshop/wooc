BEGIN IMMEDIATE;
-- The physical coordinates remain the join key for the existing MIME/CRM cache.
-- A mailbox UID is never allocated locally.
CREATE TABLE local_mail(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 account TEXT NOT NULL, folder TEXT NOT NULL, validity INTEGER NOT NULL, uid INTEGER NOT NULL,
 local_folder TEXT NOT NULL, unread INTEGER NOT NULL, date_utc INTEGER NOT NULL, revision INTEGER NOT NULL DEFAULT 1,
 UNIQUE(account,folder,validity,uid)
);
CREATE INDEX local_page ON local_mail(account,local_folder,date_utc DESC,id DESC);
CREATE TABLE move_jobs(
 id INTEGER PRIMARY KEY AUTOINCREMENT, mail_id INTEGER NOT NULL UNIQUE REFERENCES local_mail(id),
 target TEXT NOT NULL, phase TEXT NOT NULL CHECK(phase IN ('queued','dispatch','verify','review')),
 attempts INTEGER NOT NULL DEFAULT 0, due INTEGER NOT NULL DEFAULT 0,
 created INTEGER NOT NULL DEFAULT(unixepoch()), dest_validity INTEGER, first_uid INTEGER, fingerprint BLOB
);
CREATE INDEX ready_moves ON move_jobs(due,phase);
CREATE TABLE retired_locations(account TEXT,folder TEXT,validity INTEGER,uid INTEGER,PRIMARY KEY(account,folder,validity,uid));
CREATE TABLE mailbox_epochs(account TEXT,folder TEXT,validity INTEGER,PRIMARY KEY(account,folder));
CREATE TABLE smtp_envelopes(operation_id TEXT PRIMARY KEY REFERENCES outgoing_operations(operation_id), sender TEXT NOT NULL, recipients TEXT NOT NULL, attempts INTEGER DEFAULT 0, due INTEGER DEFAULT 0);
CREATE TABLE sent_links(operation_id TEXT PRIMARY KEY REFERENCES outgoing_operations(operation_id),account TEXT,folder TEXT,validity INTEGER,uid INTEGER,UNIQUE(account,folder,validity,uid));
CREATE TABLE legacy_moves(key TEXT PRIMARY KEY,payload TEXT NOT NULL);
INSERT INTO legacy_moves SELECT key,payload FROM settings WHERE
 key GLOB 'local-move:*' OR key GLOB 'move-queue:*' OR key GLOB 'move-running:*'
 OR key GLOB 'move-review:*' OR key GLOB 'move-dispatch:*' OR key GLOB 'move-confirmed:*';
-- Older builds could remove the source header immediately after tagged OK.
-- Reconstruct only from a real saved source tuple and an unambiguous account.
-- A copy already linked to its exact raw original at the destination wins.
WITH saved AS MATERIALIZED (
 SELECT substr(key,12) AS suffix,payload FROM legacy_moves
 WHERE key GLOB 'local-move:*' AND json_valid(payload) AND json_valid(substr(key,12))
), accounts AS (
 SELECT DISTINCT account FROM headers WHERE json_valid(account)
 UNION SELECT account FROM pending_mail_moves WHERE json_valid(account)
 UNION SELECT json_extract(payload,'$.account') FROM legacy_moves
 WHERE key GLOB 'move-confirmed:*' AND json_valid(payload)
 UNION SELECT json_extract(substr(key,15),'$[0]') FROM legacy_moves
 WHERE key GLOB 'move-dispatch:*' AND json_valid(substr(key,15))
), recovered AS (
 SELECT s.suffix,s.payload,min(a.account) AS account,
 json_extract(s.suffix,'$[1]') AS f,json_extract(s.suffix,'$[2]') AS v,json_extract(s.suffix,'$[3]') AS u
 FROM saved s JOIN accounts a ON CASE WHEN json_valid(a.account) THEN json_extract(a.account,'$[2]') END=json_extract(s.suffix,'$[0]')
 GROUP BY s.suffix HAVING count(*)=1
)
INSERT OR IGNORE INTO headers(account,folder,validity,uid,payload,date_utc)
 SELECT account,f,v,u,json_object(
 'account',account,'folder',f,'uid',u,'validity',v,'key',v||':'||u,
 'subject',coalesce(json_extract(payload,'$.email.subject'),''),
 'date',coalesce(json_extract(payload,'$.email.date'),''),
 'sender',coalesce(json_extract(payload,'$.email.sender'),''),
 'address',coalesce(json_extract(payload,'$.email.address'),''),
 'message_id',coalesce(json_extract(payload,'$.email.messageId'),''),
 'preview',coalesce(json_extract(payload,'$.email.preview'),''),
 'unread',json(iif(json_extract(payload,'$.email.unread'),'true','false')),
 'starred',json(iif(json_extract(payload,'$.email.starred'),'true','false'))),
 coalesce(json_extract(payload,'$.email.timestamp')/1000,0)
 FROM recovered r WHERE v BETWEEN 1 AND 4294967295 AND u BETWEEN 1 AND 4294967295
 AND typeof(f)='text' AND json_type(payload,'$.email')='object' AND length(json_extract(payload,'$.target'))>0
 AND NOT EXISTS(SELECT 1 FROM legacy_moves c JOIN mail_locations l ON l.message_id=json_extract(c.payload,'$.message_id')
 JOIN headers h USING(account,folder,validity,uid)
 WHERE c.key='move-confirmed:'||r.suffix AND json_valid(c.payload)
 AND l.account=r.account AND l.folder=json_extract(r.payload,'$.target'));
INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc)
 SELECT account,folder,validity,uid,folder,coalesce(json_extract(payload,'$.unread'),0),coalesce(date_utc,0) FROM headers;
CREATE TRIGGER local_insert AFTER INSERT ON headers
WHEN NOT EXISTS(SELECT 1 FROM retired_locations WHERE account=new.account AND folder=new.folder AND validity=new.validity AND uid=new.uid)
BEGIN
 INSERT INTO local_mail(account,folder,validity,uid,local_folder,unread,date_utc)
 VALUES(new.account,new.folder,new.validity,new.uid,new.folder,coalesce(json_extract(new.payload,'$.unread'),0),coalesce(new.date_utc,0))
 ON CONFLICT(account,folder,validity,uid) DO UPDATE SET unread=excluded.unread,date_utc=excluded.date_utc,revision=revision+1;
END;
CREATE TRIGGER local_update AFTER UPDATE OF payload ON headers BEGIN
 UPDATE local_mail SET revision=revision+1,unread=coalesce(json_extract(new.payload,'$.unread'),0),date_utc=coalesce(new.date_utc,0)
 WHERE account=new.account AND folder=new.folder AND validity=new.validity AND uid=new.uid;
END;
-- Legacy jobs used two key formats. Only a sole, undispatched queued
-- operation with matching account and source may be replayed automatically.
WITH legacy AS MATERIALIZED (
 SELECT key,payload,json_array(json_extract(payload,'$.host'),json_extract(payload,'$.port'),json_extract(payload,'$.login')) AS acct
 FROM legacy_moves WHERE json_valid(payload) AND (key GLOB 'move-queue:*' OR key GLOB 'move-running:*' OR key GLOB 'move-review:*')
)
INSERT OR IGNORE INTO move_jobs(mail_id,target,phase)
 SELECT l.id,json_extract(s.payload,'$.target'),CASE WHEN s.key='move-queue:'||json_array(CASE WHEN json_valid(l.account) THEN json_extract(l.account,'$[2]') END,l.folder,l.validity,l.uid)
 AND NOT EXISTS(SELECT 1 FROM legacy_moves WHERE key IN ('move-dispatch:'||json_array(l.account,l.folder,l.validity,l.uid),'move-review:'||substr(s.key,12),'move-running:'||substr(s.key,12),'move-confirmed:'||substr(s.key,12)))
 AND NOT EXISTS(SELECT 1 FROM pending_mail_moves WHERE account=l.account AND source_folder=l.folder AND source_validity=l.validity AND source_uid=l.uid)
 THEN 'queued' ELSE 'review' END
 FROM legacy s JOIN local_mail l ON l.account=s.acct AND l.folder=json_extract(s.payload,'$.folder')
 AND l.validity=json_extract(s.payload,'$.validity') AND l.uid=json_extract(s.payload,'$.uid')
 WHERE length(json_extract(s.payload,'$.target'))>0;
INSERT OR IGNORE INTO move_jobs(mail_id,target,phase)
 SELECT l.id,p.target_folder,'review' FROM pending_mail_moves p JOIN local_mail l
 ON l.account=p.account AND l.folder=p.source_folder AND l.validity=p.source_validity AND l.uid=p.source_uid;
INSERT OR IGNORE INTO move_jobs(mail_id,target,phase)
 SELECT l.id,json_extract(s.payload,'$.target'),'review' FROM local_mail l JOIN legacy_moves s
 ON s.key='move-dispatch:'||json_array(l.account,l.folder,l.validity,l.uid)
 OR s.key='local-move:'||json_array(CASE WHEN json_valid(l.account) THEN json_extract(l.account,'$[2]') END,l.folder,l.validity,l.uid)
 WHERE json_valid(s.payload) AND length(json_extract(s.payload,'$.target'))>0;
UPDATE local_mail SET local_folder=(SELECT target FROM move_jobs WHERE mail_id=local_mail.id)
 WHERE id IN (SELECT mail_id FROM move_jobs);
DELETE FROM settings WHERE key IN (SELECT key FROM legacy_moves);
CREATE VIEW local_headers AS SELECT l.id,l.account,l.folder,l.validity,l.uid,l.local_folder,l.date_utc,
 json_set(h.payload,'$.local_id',l.id,'$.revision',l.revision,'$.local_folder',l.local_folder,'$.sync_status',j.phase,'$.outgoing_id',s.operation_id) AS payload
 FROM local_mail l JOIN headers h USING(account,folder,validity,uid)
 LEFT JOIN move_jobs j ON j.mail_id=l.id
 LEFT JOIN sent_links s USING(account,folder,validity,uid)
 LEFT JOIN missing_mail_locations m USING(account,folder,validity,uid)
 LEFT JOIN mailbox_epochs e ON e.account=l.account AND e.folder=l.folder
 WHERE j.mail_id IS NOT NULL OR (m.uid IS NULL AND (e.validity IS NULL OR e.validity=l.validity));
INSERT INTO storage_migrations VALUES(17);
PRAGMA user_version=17;
COMMIT;
