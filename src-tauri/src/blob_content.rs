//! Content-addressed storage for attachment and archive bytes (schema 31).
//!
//! Binary content is stored once in `blob_content(sha256)`. Attachment and archive
//! rows keep their own metadata/links. Legacy direct writes with inline `content`
//! remain readable through `COALESCE(blob.content, inline.content)`.
use rusqlite::{Connection, OptionalExtension, params};

pub(super) const SCHEMA_VERSION: i64 = 31;

/// Compute the content hash used as the shared blob key.
pub(super) fn hash_bytes(content: &[u8]) -> String {
    crate::ocr::sha256_hex(content)
}

fn store_with_hash(conn: &Connection, hash: &str, content: &[u8]) -> Result<(), String> {
    let existing: Option<Vec<u8>> = conn
        .query_row(
            "SELECT content FROM blob_content WHERE sha256=?1",
            [hash],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    match existing {
        Some(stored) if stored.as_slice() == content => Ok(()),
        Some(_) => Err(format!(
            "Обнаружена коллизия SHA-256 для бинарного содержимого ({hash}); запись отменена без объединения разных файлов"
        )),
        None => {
            conn.execute(
                "INSERT INTO blob_content(sha256,size,content) VALUES(?1,?2,?3)",
                params![hash, content.len() as i64, content],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        }
    }
}

/// Store `content` once (verified by byte equality on an existing hash) and return its SHA-256.
pub(super) fn store_blob(conn: &Connection, content: &[u8]) -> Result<String, String> {
    let hash = hash_bytes(content);
    store_with_hash(conn, &hash, content)?;
    Ok(hash)
}

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version >= SCHEMA_VERSION {
        return Ok(db);
    }
    // Preserve a durable, verified snapshot before rewriting existing payloads.
    let backup = migration_backup(&db)?;
    db.execute_batch("PRAGMA foreign_keys=OFF;")
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        db.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| e.to_string())?;
        let inner = rebuild(&db);
        match inner {
            Ok(()) => {
                if let Err(error) = db.execute_batch("COMMIT;") {
                    let _ = db.execute_batch("ROLLBACK;");
                    return Err(error.to_string());
                }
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
                log::info!("Verified pre-v31 backup retained at {}", path.display());
            }
            Ok(db)
        }
        Err(error) => {
            let _ = fk;
            Err(error)
        }
    }
}

fn migration_backup(db: &Connection) -> Result<Option<std::path::PathBuf>, String> {
    let count: i64 = db.query_row(
        "SELECT (SELECT count(*) FROM attachments)+(SELECT count(*) FROM document_archive)",
        [], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if count == 0 { return Ok(None); }
    let filename: String = db.query_row(
        "SELECT file FROM pragma_database_list WHERE name='main'", [], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    // In-memory databases are synthetic fixtures and have no persistent file.
    if filename.is_empty() { return Ok(None); }
    let path = std::path::PathBuf::from(filename);
    let bytes = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    let wal = std::fs::metadata(path.with_file_name(format!("{}-wal",
        path.file_name().unwrap_or_default().to_string_lossy())))
        .map(|m| m.len()).unwrap_or(0);
    let required = bytes.saturating_add(wal).saturating_mul(3).saturating_add(64 * 1024 * 1024);
    if let Some(free) = crate::mail_identity::available_space(path.parent().unwrap_or(std::path::Path::new("."))) {
        if free < required {
            return Err(format!("Недостаточно места для безопасной миграции 31: требуется около {} МБ, доступно {} МБ", required / 1048576, free / 1048576));
        }
    }
    // Use the existing verified snapshot implementation; retain it after success.
    // The small isolated migration fixture does not contain the full profile schema.
    #[cfg(test)]
    {
        let full: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='outgoing_operations')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if !full { return Ok(None); }
    }
    crate::storage_backup::create_backup_at(&path).map(Some)
}

fn rebuild(db: &Connection) -> Result<(), String> {
    let attachments_v31: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('attachments') WHERE name='blob_sha256')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let archive_has_content: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('document_archive') WHERE name='content')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if attachments_v31 && !archive_has_content {
        // Already migrated schema (for example a version marker was reset in a test).
        db.execute(
            "INSERT OR IGNORE INTO storage_migrations(version) VALUES(31)",
            [],
        )
        .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=31;")
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS blob_content(
           sha256 TEXT PRIMARY KEY NOT NULL,
           size INTEGER NOT NULL CHECK(size>=0),
           content BLOB NOT NULL
         );
         DROP TABLE IF EXISTS attachments_v31;
         CREATE TABLE attachments_v31 (
           id INTEGER PRIMARY KEY,
           message_id TEXT NOT NULL REFERENCES mail_messages(id),
           part_path TEXT NOT NULL,
           filename TEXT NOT NULL,
           mime_type TEXT NOT NULL,
           content BLOB,
           blob_sha256 TEXT REFERENCES blob_content(sha256),
           UNIQUE(message_id,part_path)
         );
         DROP TABLE IF EXISTS document_archive_v31;
         CREATE TABLE document_archive_v31 (
           id INTEGER PRIMARY KEY,
           sha256 TEXT NOT NULL UNIQUE REFERENCES blob_content(sha256),
           filename TEXT NOT NULL,
           mime_type TEXT NOT NULL,
           size INTEGER NOT NULL CHECK(size>=0),
           status TEXT NOT NULL DEFAULT 'available' CHECK(status IN ('available','missing')),
           created_at INTEGER NOT NULL DEFAULT(unixepoch()),
           last_verified_at INTEGER NOT NULL DEFAULT(unixepoch())
         );",
    )
    .map_err(|e| e.to_string())?;

    // Read one payload at a time: a row count alone does not bound BLOB memory.
    let mut last_id: i64 = 0;
    loop {
        let rows: Vec<(i64, String, String, String, String, Option<Vec<u8>>)> = {
            let mut stmt = db
                .prepare(
                    "SELECT id,message_id,part_path,filename,mime_type,content
                     FROM attachments WHERE id>?1 ORDER BY id LIMIT 1",
                )
                .map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map([last_id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            mapped
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        if rows.is_empty() {
            break;
        }
        for (id, message_id, part_path, filename, mime_type, content) in rows {
            last_id = id;
            let hash = match content.as_deref() {
                Some(bytes) => Some(store_blob(db, bytes)?),
                None => None,
            };
            db.execute(
                "INSERT INTO attachments_v31(id,message_id,part_path,filename,mime_type,content,blob_sha256)
                 VALUES(?1,?2,?3,?4,?5,NULL,?6)",
                params![id, message_id, part_path, filename, mime_type, hash],
            )
            .map_err(|e| e.to_string())?;
        }
        db.execute("DELETE FROM attachments WHERE id<=?1", [last_id])
            .map_err(|e| e.to_string())?;
    }

    // Offline archive: reuse the same shared store (one physical copy per SHA-256).
    let mut last_id: i64 = 0;
    loop {
        let rows: Vec<(i64, String, String, String, i64, Vec<u8>, String, i64, i64)> = {
            let mut stmt = db
                .prepare(
                    "SELECT id,sha256,filename,mime_type,size,content,status,created_at,last_verified_at
                     FROM document_archive WHERE id>?1 ORDER BY id LIMIT 1",
                )
                .map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map([last_id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            mapped
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        if rows.is_empty() {
            break;
        }
        for (id, sha256, filename, mime_type, size, content, status, created_at, last_verified_at) in rows {
            last_id = id;
            if hash_bytes(&content) != sha256 || content.len() as i64 != size {
                return Err(format!("Архивный документ {id}: контрольная сумма или размер не совпадает; миграция отменена"));
            }
            store_with_hash(db, &sha256, &content)?;
            db.execute(
                "INSERT INTO document_archive_v31(id,sha256,filename,mime_type,size,status,created_at,last_verified_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![id, sha256, filename, mime_type, size, status, created_at, last_verified_at],
            )
            .map_err(|e| e.to_string())?;
        }
        db.execute("DELETE FROM document_archive WHERE id<=?1", [last_id])
            .map_err(|e| e.to_string())?;
    }

    // Save triggers/views that mention the rebuilt tables: ALTER TABLE RENAME
    // reparses the whole schema and fails while a dependency points at a dropped table.
    let dependents: Vec<(String, String, String)> = {
        let mut stmt = db
            .prepare(
                "SELECT type,name,sql FROM sqlite_master
                 WHERE type IN ('trigger','view') AND sql IS NOT NULL
                   AND (instr(lower(sql),'attachments')>0 OR instr(lower(sql),'document_archive')>0)",
            )
            .map_err(|e| e.to_string())?;
        let mapped = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?;
        mapped
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    for (kind, name, _) in &dependents {
        let kind = if kind == "view" { "VIEW" } else { "TRIGGER" };
        db.execute_batch(&format!("DROP {kind} IF EXISTS \"{}\"", name.replace('"', "\"\"")))
            .map_err(|e| e.to_string())?;
    }

    db.execute_batch(
        "DROP TABLE attachments;
         ALTER TABLE attachments_v31 RENAME TO attachments;
         DROP TABLE document_archive;
         ALTER TABLE document_archive_v31 RENAME TO document_archive;
         CREATE INDEX IF NOT EXISTS document_archive_hash ON document_archive(sha256);",
    )
    .map_err(|e| e.to_string())?;
    for (_, _, sql) in &dependents {
        db.execute_batch(sql).map_err(|e| e.to_string())?;
    }
    db.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS attachments_register_document AFTER INSERT ON attachments BEGIN
           INSERT OR IGNORE INTO documents(attachment_id) VALUES(NEW.id);
         END;",
    )
    .map_err(|e| e.to_string())?;
    let broken: i64 = db
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if broken > 0 {
        return Err(format!(
            "Миграция blob_content оставила {broken} нарушений внешних ключей"
        ));
    }
    db.execute(
        "INSERT OR IGNORE INTO storage_migrations(version) VALUES(31)",
        [],
    )
    .map_err(|e| e.to_string())?;
    db.execute_batch("PRAGMA user_version=31;")
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "barabachka-blob-{tag}-{}.sqlite3",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn migration_deduplicates_identical_attachment_and_archive_bytes() {
        let path = temp_path("migrate");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE storage_migrations(version INTEGER PRIMARY KEY);
             CREATE TABLE raw_messages(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, raw BLOB);",
        )
        .unwrap();
        db.execute_batch(include_str!("../migrations/0002_mail_identity.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/0003_document_analysis.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/0023_document_archive.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/0026_archive_identity.sql"))
            .unwrap();
        let identical_hash = hash_bytes(b"IDENTICAL");
        let unique_hash = hash_bytes(b"UNIQUE");
        db.execute_batch(
            "DELETE FROM documents;
             DELETE FROM mail_locations;
             INSERT INTO mail_messages(id,account,raw) VALUES('m1','acc',x'01'),('m2','acc',x'02');
             INSERT INTO attachments(id,message_id,part_path,filename,mime_type,content)
               VALUES(1,'m1','1','a.pdf','application/pdf',x'4944454E544943414C'),
                     (2,'m2','1','copy.pdf','application/pdf',x'4944454E544943414C'),
                     (3,'m2','2','unique.txt','text/plain',x'554E49515545');",
        )
        .unwrap();
        db.execute(
            "INSERT INTO document_archive(id,sha256,filename,mime_type,size,content,status,created_at,last_verified_at)
             VALUES(1,?1,'doc.pdf','application/pdf',9,x'4944454E544943414C','available',10,20),
                   (2,?2,'other.txt','text/plain',6,x'554E49515545','available',11,21)",
            params![identical_hash, unique_hash],
        )
        .unwrap();
        db.execute(
            "INSERT INTO document_archive_links(id,archive_id,attachment_id,message_id,original_filename) VALUES(1,1,1,'m1','a.pdf')",
            [],
        )
        .unwrap();
        db.execute_batch("PRAGMA user_version=30;").unwrap();
        let db = migrate(db).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 31);
        let count = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT count(*) FROM blob_content"), 2, "two unique payloads");
        assert_eq!(count("SELECT count(*) FROM attachments"), 3);
        assert_eq!(count("SELECT count(*) FROM attachments WHERE content IS NOT NULL"), 0);
        assert_eq!(count("SELECT count(*) FROM attachments a JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.id IN (1,2)"), 2);
        assert_eq!(count("SELECT count(*) FROM document_archive_links WHERE archive_id=1 AND attachment_id=1"), 1);
        assert_eq!(count("SELECT count(*) FROM documents WHERE attachment_id=1"), 1);
        assert_eq!(count("SELECT count(*) FROM pragma_foreign_key_check"), 0);
        assert_eq!(db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
        let bytes: Vec<u8> = db
            .query_row("SELECT b.content FROM attachments a JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(bytes, b"IDENTICAL");
        // New attachments through the trigger still register documents.
        db.execute(
            "INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m2','3','direct.txt','text/plain',x'FF')",
            [],
        )
        .unwrap();
        let direct_id: i64 = db.query_row("SELECT id FROM attachments WHERE filename='direct.txt'", [], |r| r.get(0)).unwrap();
        assert_eq!(count(&format!("SELECT count(*) FROM documents WHERE attachment_id={direct_id}")), 1);
        drop(db);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn collision_guard_refuses_to_merge_different_bytes() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE blob_content(sha256 TEXT PRIMARY KEY, size INTEGER NOT NULL, content BLOB NOT NULL);").unwrap();
        store_with_hash(&db, "same", b"one").unwrap();
        store_with_hash(&db, "same", b"one").unwrap();
        let error = store_with_hash(&db, "same", b"two").unwrap_err();
        assert!(error.contains("коллизия"), "{error}");
    }
}
