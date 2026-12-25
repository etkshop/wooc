//! Verified SQLite snapshots and restart-only restore. A failed operation
//! must never remove or replace the active database.
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, atomic::{AtomicU64, Ordering}},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::Manager;

// Keep this upper bound in sync with open_cache's supported migrations.
const MAX_SCHEMA_VERSION: i64 = crate::commercial_memory::SCHEMA_VERSION;
const MIN_SCHEMA_VERSION: i64 = 16;
const STAGED_NAME: &str = "restore-next.sqlite3";
const ATTEMPT_NAME: &str = "restore-attempted";
const RESTORE_SETTING: &str = "storage-last-restore";
const HOLD_UNTIL: i64 = 253402300799; // historical Sent reconciliation requires manual review
static MAINTENANCE: Mutex<()> = Mutex::new(());
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn err(e: impl std::fmt::Display) -> String { e.to_string() }

pub(super) fn maintenance_guard() -> Result<MutexGuard<'static, ()>, String> {
    MAINTENANCE.try_lock().map_err(|_| "Уже выполняется операция обслуживания хранилища".into())
}

pub(super) struct ProfileState {
    // SQLite's OS lock is released on process exit, including a crash.
    _instance: Mutex<Connection>,
    restore_error: Mutex<Option<String>>,
}

impl ProfileState {
    pub(super) fn acquire(path: &Path) -> Result<Self, String> {
        let lock = Connection::open(path.with_file_name("profile-instance.sqlite3")).map_err(err)?;
        lock.busy_timeout(Duration::from_millis(250)).map_err(err)?;
        lock.execute_batch("PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE;")
            .map_err(|_| "Профиль занят другим экземпляром Barabachka. Закройте его.".to_string())?;
        Ok(Self { _instance: Mutex::new(lock), restore_error: Mutex::new(None) })
    }

    pub(super) fn set_restore_error(&self, value: Option<String>) {
        if let Ok(mut error) = self.restore_error.lock() { *error = value; }
    }
}

fn parent(path: &Path) -> Result<&Path, String> {
    path.parent().ok_or_else(|| "Нет каталога профиля".into())
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
}

fn unique_name() -> String {
    format!("mail-{}-{}-{}.sqlite3", now_ms(), std::process::id(), SEQUENCE.fetch_add(1, Ordering::Relaxed))
}

fn valid_name(name: &str) -> bool {
    name.strip_prefix("mail-").and_then(|v| v.strip_suffix(".sqlite3"))
        .is_some_and(|v| !v.is_empty() && v.len() <= 100 && v.bytes().all(|c| c.is_ascii_digit() || c == b'-'))
}

fn legacy_backup_name(name:&str)->bool {
    name.strip_prefix("mail-cache.sqlite3.pre-v30-").and_then(|v|v.strip_suffix(".bak"))
        .is_some_and(|v|!v.is_empty()&&v.len()<=40&&v.bytes().all(|c|c.is_ascii_digit()))
}

fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(err(e)),
    }
}

fn regular_file(path: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if !meta.file_type().is_file() { return Err("Ожидается обычный файл базы, не ссылка".into()); }
    Ok(meta)
}

fn backup_dir(path: &Path) -> Result<PathBuf, String> {
    let dir = parent(path)?.join("backups");
    fs::create_dir_all(&dir).map_err(err)?;
    if !fs::symlink_metadata(&dir).map_err(err)?.file_type().is_dir() {
        return Err("Каталог резервных копий не должен быть ссылкой".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(err)?;
    }
    Ok(dir)
}

fn create_private_file(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(err)
}

fn sync_file(path: &Path) -> Result<(), String> {
    OpenOptions::new().read(true).write(true).open(path).map_err(err)?.sync_all().map_err(err)
}

#[cfg(unix)]
fn sync_dir(path: &Path) -> Result<(), String> { File::open(path).map_err(err)?.sync_all().map_err(err) }
#[cfg(not(unix))]
fn sync_dir(_path: &Path) -> Result<(), String> { Ok(()) }

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn no_sidecars(path: &Path) -> Result<(), String> {
    for suffix in ["-wal", "-shm", "-journal"] {
        if exists(&sidecar(path, suffix))? {
            return Err("Обнаружен активный или незавершённый журнал SQLite. Восстановление остановлено.".into());
        }
    }
    Ok(())
}

fn read_only(path: &Path) -> Result<Connection, String> {
    regular_file(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    db.busy_timeout(Duration::from_secs(5)).map_err(err)?;
    crate::mail_identity::register_hash_function(&db)?;
    db.create_scalar_function(
        "barabachka_lower", 1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8 | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|v| v.to_lowercase())),
    ).map_err(err)?;
    Ok(db)
}

fn validate(path: &Path) -> Result<i64, String> {
    let db = read_only(path)?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(err)?;
    if !(MIN_SCHEMA_VERSION..=MAX_SCHEMA_VERSION).contains(&version) {
        return Err(format!("Неподдерживаемая версия базы: {version}"));
    }
    let core: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('settings','storage_migrations','mail_messages','mail_locations','attachments','outgoing_operations','local_mail')",
        [], |r| r.get(0),
    ).map_err(err)?;
    if core != 7 { return Err("Файл не содержит обязательные таблицы Barabachka".into()); }
    let check: String = db.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0)).map_err(err)?;
    if check != "ok" { return Err("SQLite integrity_check выявил повреждение резервной копии".into()); }
    let mut stmt = db.prepare("PRAGMA foreign_key_check").map_err(err)?;
    if stmt.exists([]).map_err(err)? {
        return Err("SQLite foreign_key_check выявил нарушенные связи".into());
    }
    Ok(version)
}

// VACUUM INTO captures a consistent SQLite snapshot, including committed WAL
// pages. Do not copy the main file alone while the application is running.
fn snapshot(source: &Path, target: &Path) -> Result<(), String> {
    let name = target.to_str().ok_or("Путь к резервной копии не поддерживается")?;
    drop(create_private_file(target)?);
    let result = (|| {
        let db = read_only(source)?;
        db.execute("VACUUM INTO ?1", [name]).map_err(err)?;
        drop(db);
        validate(target)?;
        sync_file(target)?;
        no_sidecars(target)?;
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(target); }
    result
}

fn publish_snapshot(source: &Path, target: &Path) -> Result<(), String> {
    if exists(target)? { return Err("Файл назначения уже существует".into()); }
    let partial = target.with_extension("partial");
    snapshot(source, &partial)?;
    if let Err(e) = fs::rename(&partial, target) {
        let _ = fs::remove_file(&partial);
        return Err(err(e));
    }
    sync_dir(parent(target)?)
}

pub(super) fn create_backup_at(path: &Path) -> Result<PathBuf, String> {
    let target = backup_dir(path)?.join(unique_name());
    publish_snapshot(path, &target)?;
    Ok(target)
}

fn staged(path: &Path) -> PathBuf { path.with_file_name(STAGED_NAME) }
fn attempted(path: &Path) -> PathBuf { path.with_file_name(ATTEMPT_NAME) }

fn prepare_restore_at(path: &Path, name: &str) -> Result<(), String> {
    if !valid_name(name) { return Err("Некорректное имя резервной копии".into()); }
    let source = backup_dir(path)?.join(name);
    let candidate = staged(path);
    if exists(&attempted(path))? { return Err("Отмените предыдущую незавершённую попытку восстановления".into()); }
    no_sidecars(&candidate)?;
    // Stage a separate copy; the selected original backup remains immutable.
    publish_snapshot(&source, &candidate)
}

fn cancel_restore_at(path: &Path) -> Result<(), String> {
    // Only the reserved staging file and its journals may be discarded, not
    // the active database or any original backup. No restore runs in parallel.
    let candidate = staged(path);
    for base in [&candidate, &candidate.with_extension("partial")] {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let file = sidecar(base, suffix);
            if exists(&file)? {
                if fs::symlink_metadata(&file).map_err(err)?.file_type().is_dir() {
                    return Err("Неожиданный каталог на месте файла восстановления".into());
                }
                fs::remove_file(&file).map_err(err)?;
            }
        }
    }
    let marker = attempted(path);
    if exists(&marker)? { fs::remove_file(marker).map_err(err)?; }
    sync_dir(parent(path)?)
}

// Before replacing a database pathname, all of its WAL pages must have been
// checkpointed and all SQLite connections closed. Never unlink live journals.
fn checkpoint_closed(path: &Path) -> Result<(), String> {
    regular_file(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(err)?;
    db.busy_timeout(Duration::from_secs(2)).map_err(err)?;
    let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).map_err(err)?;
    if busy != 0 { return Err("База занята; восстановление отменено".into()); }
    drop(db);
    no_sidecars(path)
}

fn quarantine_restored(db: &mut Connection, rollback: Option<&str>) -> Result<(), String> {
    let tx = db.transaction().map_err(err)?;
    let outgoing = tx.execute(
        "UPDATE outgoing_operations SET status='uncertain', error='Восстановлено из резервной копии. SMTP автоматически не повторяется.' WHERE status IN ('queued','sending')",
        [],
    ).map_err(err)?;
    tx.execute(
        "INSERT INTO outgoing_sync_schedule(operation_id,next_attempt,attempts) SELECT operation_id,?1,0 FROM outgoing_operations WHERE 1 ON CONFLICT(operation_id) DO UPDATE SET next_attempt=excluded.next_attempt",
        [HOLD_UNTIL],
    ).map_err(err)?;
    let moves = tx.execute("UPDATE move_jobs SET phase='review' WHERE phase!='review'", []).map_err(err)?;
    let rules = tx.execute("UPDATE mail_rules SET enabled=0 WHERE enabled!=0", []).map_err(err)?;
    for key in ["ai-enabled", "ai-paid-allowed", "ai-web-search-consent", "crm-dadata-auto-enabled"] {
        tx.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,'false')", [key]).map_err(err)?;
    }
    let notice = serde_json::json!({
        "restored_at": (now_ms() / 1000) as u64,
        "rollback": rollback,
        "outgoing_held": outgoing,
        "moves_held": moves,
        "rules_disabled": rules
    });
    tx.execute("INSERT OR REPLACE INTO settings(key,payload) VALUES(?1,?2)", params![RESTORE_SETTING, notice.to_string()]).map_err(err)?;
    tx.commit().map_err(err)
}

// Called only during setup, with the exclusive profile-instance lock held,
// before starting any mail, CRM, rule or document worker.
pub(super) fn apply_pending(path: &Path) -> Result<(), String> {
    let candidate = staged(path);
    let marker = attempted(path);
    if !exists(&candidate)? {
        if exists(&candidate.with_extension("partial"))? {
            return Err("Подготовка восстановления прервана. Отмените незавершённую операцию в настройках.".into());
        }
        // A crash after the atomic replacement may leave only the marker.
        // Do not reapply any snapshot.
        if exists(&marker)? { fs::remove_file(&marker).map_err(err)?; }
        return Ok(());
    }
    if exists(&marker)? {
        return Err("Предыдущая попытка восстановления не завершилась. Автоматический повтор заблокирован; отмените её и подготовьте копию заново.".into());
    }
    create_private_file(&marker)?.sync_all().map_err(err)?;
    sync_dir(parent(path)?)?;
    validate(&candidate)?;
    // A verified rollback is mandatory if an active file already exists.
    // If the live database is too damaged to snapshot, fail closed.
    let rollback = if exists(path)? {
        checkpoint_closed(path)?;
        Some(create_backup_at(path)?)
    } else {
        no_sidecars(path)?;
        None
    };
    {
        let mut db = super::open_cache(&candidate)?;
        quarantine_restored(&mut db, rollback.as_ref().and_then(|p| p.file_name()).and_then(|n| n.to_str()))?;
        let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0)).map_err(err)?;
        if mode.to_ascii_lowercase() != "wal" { return Err("Не удалось подготовить WAL восстановленной базы".into()); }
    }
    // A read-only validation of a WAL database may itself leave empty
    // sidecars. Always perform the final checkpoint/close AFTER validation.
    validate(&candidate)?;
    checkpoint_closed(&candidate)?;
    no_sidecars(&candidate)?;
    sync_file(&candidate)?;
    if exists(path)? { checkpoint_closed(path)?; }
    no_sidecars(path)?;
    // Same-directory atomic replacement. Never delete or rename away the
    // active file first. The rollback snapshot is already verified and durable.
    fs::rename(&candidate, path).map_err(err)?;
    // The replacement is committed. A leftover marker is harmless.
    if let Err(e) = fs::remove_file(&marker) { log::warn!("Restore marker cleanup: {}", e); }
    if let Err(e) = sync_dir(parent(path)?) {
        log::warn!("Restored profile directory sync: {}", e);
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct BackupEntry {
    name: String,
    path: String,
    bytes: u64,
    modified_at: u64,
    restorable: bool,
}

#[derive(Serialize)]
pub(super) struct BackupStatus {
    backups: Vec<BackupEntry>,
    pending: bool,
    startup_error: Option<String>,
    last_restore: Option<serde_json::Value>,
}

fn status_at(path: &Path, startup_error: Option<String>) -> Result<BackupStatus, String> {
    let mut backups = Vec::new();
    for entry in fs::read_dir(backup_dir(path)?).map_err(err)? {
        let entry = entry.map_err(err)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !valid_name(&name) || !entry.file_type().map_err(err)?.is_file() { continue; }
        let meta = entry.metadata().map_err(err)?;
        backups.push(BackupEntry {
            name,
            path: entry.path().to_string_lossy().into_owned(),
            bytes: meta.len(),
            restorable: true,
            modified_at: meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0),
        });
    }
    for entry in fs::read_dir(parent(path)?).map_err(err)? {
        let entry=entry.map_err(err)?;
        let name=entry.file_name().to_string_lossy().into_owned();
        if !legacy_backup_name(&name)||!entry.file_type().map_err(err)?.is_file(){continue;}
        let meta=entry.metadata().map_err(err)?;
        backups.push(BackupEntry{name,path:entry.path().to_string_lossy().into_owned(),bytes:meta.len(),restorable:false,
            modified_at:meta.modified().ok().and_then(|t|t.duration_since(UNIX_EPOCH).ok()).map(|d|d.as_secs()).unwrap_or(0)});
    }
    backups.sort_by(|a, b| b.modified_at.cmp(&a.modified_at).then_with(|| b.name.cmp(&a.name)));
    let last_restore = if exists(path)? {
        let db = read_only(path)?;
        let raw: Option<String> = db.query_row("SELECT payload FROM settings WHERE key=?1", [RESTORE_SETTING], |r| r.get(0)).optional().map_err(err)?;
        raw.and_then(|s| serde_json::from_str(&s).ok())
    } else { None };
    Ok(BackupStatus { backups, pending: exists(&staged(path))? || exists(&staged(path).with_extension("partial"))? || exists(&attempted(path))?, startup_error, last_restore })
}

#[tauri::command(async)]
pub(super) fn storage_backup_status(app_handle: tauri::AppHandle) -> Result<BackupStatus, String> {
    let startup_error = app_handle.state::<ProfileState>().restore_error.lock().map_err(err)?.clone();
    status_at(&super::cache_path(&app_handle)?, startup_error)
}

#[tauri::command(async)]
pub(super) fn storage_prepare_restore(name: String, app_handle: tauri::AppHandle) -> Result<(), String> {
    let _guard = maintenance_guard()?;
    prepare_restore_at(&super::cache_path(&app_handle)?, &name)?;
    app_handle.state::<ProfileState>().set_restore_error(None);
    Ok(())
}

fn delete_backup_at(path:&Path,name:&str)->Result<u64,String>{
    if exists(&staged(path))?||exists(&staged(path).with_extension("partial"))?||exists(&attempted(path))?{
        return Err("Сначала завершите или отмените восстановление.".into());
    }
    let dir=if valid_name(name){backup_dir(path)?}else if legacy_backup_name(name){parent(path)?.to_path_buf()}else{return Err("Недопустимое имя резервной копии.".into());};
    let target=dir.join(name);
    let bytes=regular_file(&target)?.len();
    no_sidecars(&target)?;
    fs::remove_file(&target).map_err(err)?;
    sync_dir(&dir)?;
    Ok(bytes)
}

#[tauri::command(async)]
pub(super) fn storage_delete_backup(name:String,app_handle:tauri::AppHandle)->Result<u64,String>{
    let _guard=maintenance_guard()?;
    delete_backup_at(&super::cache_path(&app_handle)?,&name)
}

#[tauri::command(async)]
pub(super) fn storage_cancel_restore(app_handle: tauri::AppHandle) -> Result<(), String> {
    let _guard = maintenance_guard()?;
    cancel_restore_at(&super::cache_path(&app_handle)?)?;
    app_handle.state::<ProfileState>().set_restore_error(None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("barabachka-backup-test-{}", unique_name()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn live(&self) -> PathBuf { self.0.join("mail-cache.sqlite3") }
    }
    impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    #[test]
    fn backup_includes_committed_wal_and_restore_preserves_rollback_and_quarantines_smtp() {
        let temp = Temp::new();
        let live = temp.live();
        let db = crate::open_cache(&live).unwrap();
        db.execute("INSERT INTO settings(key,payload) VALUES('backup-test','old')", []).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('test-message','a',x'0102ff')", []).unwrap();
        let hash = crate::blob_content::store_blob(&db, &[255,1,2]).unwrap();
        db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,blob_sha256) VALUES('test-message','1','a.pdf','application/pdf',?1),('test-message','2','copy.pdf','application/pdf',?1)", [&hash]).unwrap();
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES('q','a',x'01','queued'),('s','a',x'02','sending'),('a','a',x'03','accepted')", []).unwrap();
        let backup = create_backup_at(&live).unwrap();
        assert_eq!(validate(&backup).unwrap(), crate::commercial_memory::SCHEMA_VERSION);
        assert_eq!(read_only(&backup).unwrap().query_row("SELECT raw FROM mail_messages WHERE id='test-message'", [], |r| r.get::<_,Vec<u8>>(0)).unwrap(), vec![1,2,255]);
        db.execute("UPDATE settings SET payload='new' WHERE key='backup-test'", []).unwrap();
        drop(db);
        prepare_restore_at(&live, backup.file_name().unwrap().to_str().unwrap()).unwrap();
        assert!(prepare_restore_at(&live, backup.file_name().unwrap().to_str().unwrap()).is_err());
        assert_eq!(read_only(&live).unwrap().query_row("SELECT payload FROM settings WHERE key='backup-test'", [], |r| r.get::<_,String>(0)).unwrap(), "new");
        let _instance = ProfileState::acquire(&live).unwrap();
        apply_pending(&live).unwrap();
        let restored = crate::open_cache(&live).unwrap();
        assert_eq!(restored.query_row("SELECT payload FROM settings WHERE key='backup-test'", [], |r| r.get::<_,String>(0)).unwrap(), "old");
        assert_eq!(restored.query_row("SELECT b.content FROM attachments a JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE a.message_id='test-message' AND a.part_path='1'", [], |r| r.get::<_,Vec<u8>>(0)).unwrap(), vec![255,1,2]);
        assert_eq!(restored.query_row("SELECT count(*) FROM attachments WHERE message_id='test-message' AND blob_sha256 IS NOT NULL AND content IS NULL", [], |r| r.get::<_,i64>(0)).unwrap(), 2);
        assert_eq!(restored.query_row("SELECT count(*) FROM blob_content WHERE sha256=?1", [&hash], |r| r.get::<_,i64>(0)).unwrap(), 1);
        assert_eq!(restored.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_,i64>(0)).unwrap(), 0);
        assert_eq!(restored.query_row("SELECT count(*) FROM outgoing_operations WHERE status='uncertain'", [], |r| r.get::<_,i64>(0)).unwrap(), 2);
        assert_eq!(restored.query_row("SELECT status FROM outgoing_operations WHERE operation_id='a'", [], |r| r.get::<_,String>(0)).unwrap(), "accepted");
        assert!(crate::pending_outgoing_operations_at(&restored).unwrap().is_empty());
        let info = status_at(&live, None).unwrap();
        let rollback = info.last_restore.unwrap()["rollback"].as_str().unwrap().to_string();
        assert_eq!(read_only(&backup_dir(&live).unwrap().join(rollback)).unwrap().query_row("SELECT payload FROM settings WHERE key='backup-test'", [], |r| r.get::<_,String>(0)).unwrap(), "new");
        assert_eq!(read_only(&backup).unwrap().query_row("SELECT status FROM outgoing_operations WHERE operation_id='q'", [], |r| r.get::<_,String>(0)).unwrap(), "queued");
        assert!(!info.pending);
        drop(restored);
        apply_pending(&live).unwrap();
        assert_eq!(status_at(&live, None).unwrap().backups.len(), 2);
    }

    #[test]
    fn corrupt_candidate_and_invalid_name_never_replace_live() {
        let temp = Temp::new();
        let live = temp.live();
        let db = crate::open_cache(&live).unwrap();
        db.execute("INSERT INTO settings(key,payload) VALUES('backup-test','keep')", []).unwrap();
        drop(db);
        assert!(prepare_restore_at(&live, "../mail-cache.sqlite3").is_err());
        fs::write(staged(&live), b"not a database").unwrap();
        assert!(apply_pending(&live).is_err());
        assert_eq!(read_only(&live).unwrap().query_row("SELECT payload FROM settings WHERE key='backup-test'", [], |r| r.get::<_,String>(0)).unwrap(), "keep");
        cancel_restore_at(&live).unwrap();
        assert!(!exists(&staged(&live)).unwrap());
        assert!(exists(&live).unwrap());
    }

    #[test]
    fn backup_deletion_is_limited_to_known_regular_files(){
        let temp=Temp::new();let live=temp.live();
        fs::write(&live,b"live").unwrap();
        let legacy="mail-cache.sqlite3.pre-v30-123.bak";
        fs::write(live.with_file_name(legacy),b"old").unwrap();
        let normal="mail-123-456-0.sqlite3";
        fs::write(backup_dir(&live).unwrap().join(normal),b"backup").unwrap();
        assert!(delete_backup_at(&live,"../mail-cache.sqlite3").is_err());
        assert!(delete_backup_at(&live,"mail-cache.sqlite3").is_err());
        fs::write(staged(&live),b"pending").unwrap();
        assert!(delete_backup_at(&live,legacy).is_err());
        fs::remove_file(staged(&live)).unwrap();
        assert_eq!(delete_backup_at(&live,legacy).unwrap(),3);
        assert_eq!(delete_backup_at(&live,normal).unwrap(),6);
        assert_eq!(fs::read(&live).unwrap(),b"live");
    }

    #[test]
    fn second_instance_is_rejected_and_lock_released_on_drop() {
        let temp = Temp::new();
        let live = temp.live();
        let first = ProfileState::acquire(&live).unwrap();
        assert!(ProfileState::acquire(&live).is_err());
        drop(first);
        assert!(ProfileState::acquire(&live).is_ok());
    }
}
