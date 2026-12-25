//! Compact identity index for original EML blobs (schema 30).
//!
//! `UNIQUE(account, raw)` indexed the full binary message, so every original was stored
//! twice. Schema 30 stores `content_hash` (SHA-256 hex) and a compact
//! `mail_messages_identity(account, content_hash)` index. Candidates are always confirmed
//! by byte equality, so a SHA-256 collision never merges two different messages.
use rusqlite::{Connection, params};

pub(super) const SCHEMA_VERSION: i64 = 30;

/// Register the SQL helper used by the hash maintenance triggers.
/// Writes to `mail_messages` must use a connection that went through `open_cache`.
pub(super) fn register_hash_function(db: &Connection) -> Result<(), String> {
    db.create_scalar_function(
        "barabachka_sha256",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let value: Option<Vec<u8>> = ctx.get(0)?;
            Ok(value.map(|v| crate::ocr::sha256_hex(&v)))
        },
    )
    .map_err(|e| e.to_string())
}

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version >= SCHEMA_VERSION {
        return Ok(db);
    }
    let rows: i64 = db
        .query_row("SELECT count(*) FROM mail_messages", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let backup = if rows > 0 {
        Some(prepare_backup(&db)?)
    } else {
        None
    };
    // A table rebuild with foreign keys enabled would cascade/deny the DROP TABLE.
    // This pragma must be changed outside of any transaction.
    db.execute_batch("PRAGMA foreign_keys=OFF;")
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        db.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| e.to_string())?;
        let inner = (|| -> Result<(), String> {
            rebuild(&db)?;
            Ok(())
        })();
        match inner {
            Ok(()) => {
                db.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
                Ok(())
            }
            Err(error) => {
                let _ = db.execute_batch("ROLLBACK;");
                Err(error)
            }
        }
    })();
    let fk = db.execute_batch("PRAGMA foreign_keys=ON;");
    match result {
        Ok(()) => {
            fk.map_err(|e| e.to_string())?;
            if let Some(path) = backup {
                // Verified backup is no longer needed after a committed, checked migration.
                let _ = std::fs::remove_file(path);
            }
            Ok(db)
        }
        Err(error) => {
            let _ = fk;
            // Keep the verified backup on failure so the original file can be recovered.
            Err(error)
        }
    }
}

fn main_database_path(db: &Connection) -> Option<std::path::PathBuf> {
    let mut stmt = db.prepare("PRAGMA database_list").ok()?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })
        .ok()?;
    for row in rows.flatten() {
        if row.0 == "main" && !row.1.is_empty() {
            return Some(std::path::PathBuf::from(row.1));
        }
    }
    None
}

/// Free bytes available on the filesystem of `path` (best effort, Unix only).
pub(super) fn available_space(path: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let output = std::process::Command::new("df")
            .arg("-Pk")
            .arg(path)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let line = text.lines().nth(1)?;
        let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
        Some(kb.saturating_mul(1024))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn prepare_backup(db: &Connection) -> Result<std::path::PathBuf, String> {
    let Some(source) = main_database_path(db) else {
        return Err("Не удалось определить путь базы для резервной копии".into());
    };
    let size = std::fs::metadata(&source)
        .map(|m| m.len())
        .map_err(|e| format!("Не удалось проверить размер базы перед обновлением: {e}"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = source.with_file_name(format!(
        "{}.pre-v30-{stamp}.bak",
        source
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("mail-cache")
    ));
    // One full copy for the backup plus up to half the current file for the rebuild.
    let required = size.saturating_add(size / 2).saturating_add(16 * 1024 * 1024);
    if let Some(free) = available_space(
        source
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new(".")),
    ) {
        if free < required {
            return Err(format!(
                "Недостаточно свободного места для обновления базы: нужно около {} МБ, доступно {} МБ",
                required / (1024 * 1024),
                free / (1024 * 1024)
            ));
        }
    }
    let escaped = backup.to_string_lossy().replace('\'', "''");
    if let Err(error) = db.execute_batch(&format!("VACUUM INTO '{escaped}';")) {
        let _ = std::fs::remove_file(&backup);
        return Err(format!(
            "Не удалось создать резервную копию базы перед обновлением: {error}"
        ));
    }
    // Validate the copy independently before touching the original schema.
    let check = Connection::open(&backup).map_err(|e| {
        let _ = std::fs::remove_file(&backup);
        format!("Не удалось открыть резервную копию базы: {e}")
    })?;
    register_hash_function(&check).map_err(|e| {
        let _ = std::fs::remove_file(&backup);
        format!("Не удалось проверить резервную копию базы: {e}")
    })?;
    check
        .create_scalar_function(
            "barabachka_lower",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                let value: Option<String> = ctx.get(0)?;
                Ok(value.map(|v| v.to_lowercase()))
            },
        )
        .map_err(|e| {
            let _ = std::fs::remove_file(&backup);
            format!("Не удалось проверить резервную копию базы: {e}")
        })?;
    let integrity: String = check
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| {
            let _ = std::fs::remove_file(&backup);
            format!("Не удалось проверить резервную копию базы: {e}")
        })?;
    if integrity != "ok" {
        let _ = std::fs::remove_file(&backup);
        return Err(format!(
            "Резервная копия базы не прошла проверку целостности: {integrity}"
        ));
    }
    Ok(backup)
}

fn rebuild(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "DROP TABLE IF EXISTS mail_messages_v30;
         CREATE TABLE mail_messages_v30 (
           id TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
           account TEXT NOT NULL,
           raw BLOB NOT NULL,
           content_hash TEXT NOT NULL DEFAULT '',
           created_at INTEGER NOT NULL DEFAULT (unixepoch())
         );",
    )
    .map_err(|e| e.to_string())?;
    // One bounded batch at a time: memory use is one EML blob per row, never the archive.
    let mut last_rowid: i64 = 0;
    loop {
        let rows: Vec<(i64, String, String, Vec<u8>, i64)> = {
            let mut stmt = db
                .prepare(
                    "SELECT rowid,id,account,raw,created_at FROM mail_messages
                     WHERE rowid>?1 ORDER BY rowid LIMIT 32",
                )
                .map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map([last_rowid], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(|e| e.to_string())?;
            mapped
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        if rows.is_empty() {
            break;
        }
        for (rowid, id, account, raw, created_at) in rows {
            last_rowid = rowid;
            let hash = crate::ocr::sha256_hex(&raw);
            db.execute(
                "INSERT INTO mail_messages_v30(id,account,raw,content_hash,created_at)
                 VALUES(?1,?2,?3,?4,?5)",
                params![id, account, raw, hash, created_at],
            )
            .map_err(|e| e.to_string())?;
        }
        // Free old table/index pages as we go so the rebuild reuses them instead of
        // needing another full copy of the archive. Rolled back on any failure.
        db.execute(
            "DELETE FROM mail_messages WHERE rowid<=?1",
            [last_rowid],
        )
        .map_err(|e| e.to_string())?;
    }
    db.execute_batch(
        "DROP TABLE mail_messages;
         ALTER TABLE mail_messages_v30 RENAME TO mail_messages;",
    )
    .map_err(|e| e.to_string())?;
    db.execute_batch(include_str!("../migrations/0030_mail_identity_hash.sql"))
        .map_err(|e| e.to_string())?;
    let broken: i64 = db
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    if broken > 0 {
        return Err(format!(
            "mail identity migration left {broken} foreign key violations"
        ));
    }
    db.execute(
        "INSERT OR IGNORE INTO storage_migrations(version) VALUES(30)",
        [],
    )
    .map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA user_version=30;")
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Find an existing original for `account` whose bytes match exactly.
/// The hash is only a candidate filter; SHA-256 collisions are resolved by byte compare.
pub(super) fn find_message(
    conn: &Connection,
    account: &str,
    raw: &[u8],
    hash: &str,
) -> Result<Option<String>, String> {
    let mut stmt = conn
        .prepare("SELECT id, raw FROM mail_messages WHERE account=?1 AND content_hash=?2")
        .map_err(|e| e.to_string())?;
    let mut rows = stmt
        .query_map(params![account, hash], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })
        .map_err(|e| e.to_string())?;
    while let Some(row) = rows.next() {
        let (id, candidate) = row.map_err(|e| e.to_string())?;
        if candidate.as_slice() == raw {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Reuse an identical original inside one account (checked by hash and bytes) or insert it.
pub(super) fn find_or_insert_message(
    conn: &Connection,
    account: &str,
    raw: &[u8],
) -> Result<String, String> {
    let hash = crate::ocr::sha256_hex(raw);
    if let Some(id) = find_message(conn, account, raw, &hash)? {
        return Ok(id);
    }
    conn.query_row(
        "INSERT INTO mail_messages(account,raw,content_hash) VALUES(?1,?2,?3) RETURNING id",
        params![account, raw, hash],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "barabachka-mail-identity-{tag}-{}.sqlite3",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn index_columns(db: &Connection, index: &str) -> Vec<String> {
        let mut stmt = db
            .prepare(&format!("PRAGMA index_info('{index}')"))
            .unwrap();
        let mut cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(2))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        cols.sort();
        cols
    }

    #[test]
    fn migration_preserves_ids_bytes_links_and_drops_raw_index() {
        let path = temp_path("migrate");
        let (raw_a, raw_b, raw_other_account) = (
            b"From: a@example.test\r\n\r\nhello A".to_vec(),
            b"From: b@example.test\r\n\r\nhello B".to_vec(),
            b"From: a@example.test\r\n\r\nhello A".to_vec(),
        );
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE storage_migrations(version INTEGER PRIMARY KEY);
             CREATE TABLE raw_messages(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, raw BLOB);",
        )
        .unwrap();
        db.execute_batch(include_str!("../migrations/0002_mail_identity.sql"))
            .unwrap();
        db.execute_batch("DELETE FROM mail_locations;").unwrap();
        db.execute(
            "INSERT INTO mail_messages(id,account,raw,created_at) VALUES('m1','acc1',?1,100)",
            [raw_a.as_slice()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mail_messages(id,account,raw,created_at) VALUES('m2','acc1',?1,200)",
            [raw_b.as_slice()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mail_messages(id,account,raw,created_at) VALUES('m3','acc2',?1,300)",
            [raw_other_account.as_slice()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES('acc1','INBOX',7,11,'m1'),('acc2','Sent',8,12,'m3')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m2','1','doc.pdf','application/pdf',x'25504446')",
            [],
        )
        .unwrap();
        db.execute_batch(
            "CREATE TABLE document_archive(id INTEGER PRIMARY KEY, sha256 TEXT UNIQUE NOT NULL);
             CREATE TABLE document_archive_links(id INTEGER PRIMARY KEY, attachment_id INTEGER REFERENCES attachments(id), message_id TEXT REFERENCES mail_messages(id), archive_id INTEGER REFERENCES document_archive(id));
             CREATE TABLE crm_verified_mail_links(message_id TEXT PRIMARY KEY REFERENCES mail_messages(id) ON DELETE CASCADE);
             CREATE TABLE crm_extraction_queue(message_id TEXT PRIMARY KEY, fingerprint TEXT, status TEXT, error TEXT, updated_at INTEGER);
             INSERT INTO document_archive(id,sha256) VALUES(1,'abc');
             INSERT INTO document_archive_links(id,attachment_id,message_id,archive_id) VALUES(1,1,'m2',1);
             INSERT INTO crm_verified_mail_links(message_id) VALUES('m1');
             INSERT INTO crm_extraction_queue(message_id,fingerprint,status) VALUES('m1','f','done');
             PRAGMA user_version=29;",
        )
        .unwrap();
        let db = migrate(db).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            30
        );
        let count = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT count(*) FROM mail_messages"), 3);
        assert_eq!(count("SELECT count(*) FROM attachments"), 1);
        assert_eq!(count("SELECT count(*) FROM document_archive_links WHERE message_id='m2'"), 1);
        assert_eq!(count("SELECT count(*) FROM crm_verified_mail_links WHERE message_id='m1'"), 1);
        assert_eq!(count("SELECT count(*) FROM mail_locations"), 2);
        assert_eq!(
            db.query_row("SELECT raw FROM mail_messages WHERE id='m1'", [], |r| r
                .get::<_, Vec<u8>>(0))
                .unwrap(),
            raw_a
        );
        assert_eq!(
            db.query_row("SELECT created_at FROM mail_messages WHERE id='m1'", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            100
        );
        assert_eq!(
            db.query_row(
                "SELECT content_hash FROM mail_messages WHERE id='m1'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            crate::ocr::sha256_hex(&raw_a)
        );
        // No index may cover the raw BLOB after the rebuild.
        let mut stmt = db.prepare("PRAGMA index_list('mail_messages')").unwrap();
        let indexes: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert!(indexes.iter().any(|i| i == "mail_messages_identity"));
        for index in &indexes {
            assert!(
                !index_columns(&db, index).iter().any(|c| c == "raw"),
                "index {index} still covers raw"
            );
        }
        assert_eq!(index_columns(&db, "mail_messages_identity"), vec!["account".to_string(), "content_hash".to_string()]);
        assert_eq!(
            count("SELECT count(*) FROM pragma_foreign_key_check"),
            0
        );
        assert_eq!(
            db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn dedup_and_collision_handling_and_raw_updates() {
        let path = temp_path("dedup");
        drop(crate::open_cache(&path).unwrap());
        let db = crate::open_cache(&path).unwrap();
        let raw_a = b"From: same@example.test\r\n\r\nsame bytes".as_slice();
        let raw_b = b"From: other@example.test\r\n\r\ndifferent bytes".as_slice();

        // Identical copy inside one account reuses the message.
        let id1 = find_or_insert_message(&db, "acc1", raw_a).unwrap();
        let id1_again = find_or_insert_message(&db, "acc1", raw_a).unwrap();
        assert_eq!(id1, id1_again);
        // Different account keeps a separate message.
        let id_other = find_or_insert_message(&db, "acc2", raw_a).unwrap();
        assert_ne!(id1, id_other);

        // Artificial collision: same account and same hash, different bytes.
        let colliding_hash = "0".repeat(64);
        db.execute(
            "INSERT INTO mail_messages(id,account,raw,content_hash) VALUES('c1','acc3',?1,?2)",
            params![raw_a, colliding_hash],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mail_messages(id,account,raw,content_hash) VALUES('c2','acc3',?1,?2)",
            params![raw_b, colliding_hash],
        )
        .unwrap();
        // find_message confirms bytes, so each colliding stored message matches only itself.
        assert_eq!(
            find_message(&db, "acc3", raw_a, &colliding_hash).unwrap().as_deref(),
            Some("c1")
        );
        assert_eq!(
            find_message(&db, "acc3", raw_b, &colliding_hash).unwrap().as_deref(),
            Some("c2")
        );
        let third = b"From: third@example.test\r\n\r\nthird".as_slice();
        let id3 = find_or_insert_message(&db, "acc3", third).unwrap();
        assert!(id3 != "c1" && id3 != "c2");
        let count: i64 = db
            .query_row(
                "SELECT count(*) FROM mail_messages WHERE account='acc3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 3);

        // Direct writes without a hash get one via trigger; raw updates recompute it.
        db.execute(
            "INSERT INTO mail_messages(id,account,raw) VALUES('direct','acc4',?1)",
            [raw_a],
        )
        .unwrap();
        let direct_hash: String = db
            .query_row(
                "SELECT content_hash FROM mail_messages WHERE id='direct'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(direct_hash, crate::ocr::sha256_hex(raw_a));
        db.execute(
            "UPDATE mail_messages SET raw=?1 WHERE id='direct'",
            [raw_b],
        )
        .unwrap();
        let updated_hash: String = db
            .query_row(
                "SELECT content_hash FROM mail_messages WHERE id='direct'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(updated_hash, crate::ocr::sha256_hex(raw_b));

        // Reopening an already migrated cache is idempotent.
        drop(db);
        let db = crate::open_cache(&path).unwrap();
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, crate::commercial_memory::SCHEMA_VERSION);
        let messages: i64 = db
            .query_row("SELECT count(*) FROM mail_messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(messages, 6);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn compact_identity_index_shrinks_file_after_vacuum() {
        let path = temp_path("size");
        let messages = 32usize;
        let payload = 128 * 1024usize;
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE storage_migrations(version INTEGER PRIMARY KEY);
             CREATE TABLE raw_messages(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, raw BLOB);",
        )
        .unwrap();
        db.execute_batch(include_str!("../migrations/0002_mail_identity.sql"))
            .unwrap();
        let mut seed: u64 = 0x9e3779b97f4a7c15;
        for i in 0..messages {
            let mut raw = vec![0u8; payload];
            raw[..16].copy_from_slice(&(i as u128).to_le_bytes());
            for chunk in raw[16..].chunks_exact_mut(8) {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                chunk.copy_from_slice(&seed.to_le_bytes());
            }
            db.execute(
                "INSERT INTO mail_messages(id,account,raw) VALUES(?1,'acc',?2)",
                params![format!("m{i}"), raw],
            )
            .unwrap();
        }
        db.execute_batch("PRAGMA user_version=29;").unwrap();
        let before = std::fs::metadata(&path).unwrap().len();
        let db = migrate(db).unwrap();
        let after_migration = std::fs::metadata(&path).unwrap().len();
        db.execute_batch("VACUUM;").unwrap();
        let after_vacuum: i64 = db
            .query_row(
                "SELECT sum(pgsize) FROM dbstat WHERE name IN ('mail_messages','mail_messages_identity')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        drop(db);
        let after_vacuum_bytes = std::fs::metadata(&path).unwrap().len();
        eprintln!(
            "mail identity size: before={before} after_migration={after_migration} after_vacuum={after_vacuum_bytes} table_and_index_pages={after_vacuum}"
        );
        assert!(after_vacuum_bytes * 100 < before * 75, "compact index should remove duplicated EML pages");
        let count: i64 = {
            let db = Connection::open(&path).unwrap();
            db.query_row("SELECT count(*) FROM mail_messages", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(count as usize, messages);
        let _ = std::fs::remove_file(&path);
    }
}
