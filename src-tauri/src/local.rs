//! SQLite owns visible locations. A job pins its source until server proof is durable.
use super::*;
use imap_proto::types::{Response, ResponseCode, Status, UidSetMember};
use rusqlite::{OptionalExtension, TransactionBehavior::Immediate};
use std::path::Path;
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
pub(super) type Session =
    async_imap::Session<async_native_tls::TlsStream<tokio_util::compat::Compat<TcpStream>>>;
fn err(e: impl ToString) -> String {
    e.to_string()
}

pub(super) fn notify_move() {
    WAKE.notify_one();
}

pub(super) fn trace(id: &str, stage: &str) {
    if std::env::var_os("BARABACHKA_TRACE").is_some() {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        eprintln!("{}", serde_json::json!({"op":id,"stage":stage,"ms":ms}));
    }
}

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    db.execute_batch(include_str!("../migrations/0017_local_mail.sql"))
        .map_err(err)?;
    Ok(db)
}

fn header(db: &Connection, id: i64) -> Result<Incoming, String> {
    let raw: String = db
        .query_row("SELECT payload FROM local_headers WHERE id=?", [id], |r| {
            r.get(0)
        })
        .map_err(err)?;
    serde_json::from_str(&raw).map_err(err)
}

pub(super) fn publish(
    db: &Connection,
    app: &tauri::AppHandle,
    account: &str,
    folder: &str,
    v: u32,
    u: u32,
    op: &str,
) -> Result<(), String> {
    publish_with_origin(db, app, account, folder, v, u, op, None)
}

pub(super) fn publish_with_origin(
    db: &Connection,
    app: &tauri::AppHandle,
    account: &str,
    folder: &str,
    v: u32,
    u: u32,
    op: &str,
    origin: Option<&str>,
) -> Result<(), String> {
    let id:Option<i64>=db.query_row("SELECT id FROM local_headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account,folder,v,u],|r|r.get(0)).optional().map_err(err)?;
    if let Some(id) = id {
        let mut item = header(db, id)?;
        item.account = account.to_owned();
        item.trace_id = Some(op.into());
        item.origin = origin.map(str::to_owned);
        trace(op, "tauri");
        app.emit("new-email", item).map_err(err)?;
    }
    Ok(())
}

fn protected(target: &str) -> bool {
    target.trim().is_empty()
        || target.contains(['\0', '\r', '\n'])
        || target.to_lowercase().split(['/', '.']).any(|s| {
            matches!(
                s,
                "trash" | "deleted" | "deleted items" | "корзина" | "удаленные" | "удалённые"
            )
        })
}

pub(super) fn enqueue(db: &mut Connection, id: i64, target: &str) -> Result<Incoming, String> {
    if protected(target) {
        return Err("Protected mailbox".into());
    }
    let tx = db.transaction_with_behavior(Immediate).map_err(err)?;
    let current = header(&tx, id)?;
    let account: String = tx
        .query_row("SELECT account FROM local_mail WHERE id=?", [id], |r| {
            r.get(0)
        })
        .map_err(err)?;
    if current.local_folder.as_deref() != Some(target) {
        tx.execute(
            "UPDATE local_mail SET local_folder=?2,revision=revision+1 WHERE id=?1",
            params![id, target],
        )
        .map_err(err)?;
        // An in-flight job keeps its original destination. Once rebound, dispatch
        // the newest intent against the confirmed coordinates, never the old UID.
        tx.execute("INSERT INTO move_jobs(mail_id,target,phase) VALUES(?1,?2,'queued') ON CONFLICT(mail_id) DO UPDATE SET target=excluded.target,due=0,attempts=0 WHERE phase='queued'",params![id,target]).map_err(err)?;
        if current.folder == target {
            tx.execute(
                "DELETE FROM move_jobs WHERE mail_id=? AND phase='queued'",
                [id],
            )
            .map_err(err)?;
        }
    }
    let mut item = header(&tx, id)?;
    item.account = account;
    item.trace_id = Some(format!("move-{id}"));
    tx.commit().map_err(err)?;
    Ok(item)
}

#[tauri::command(async)]
pub(super) fn enqueue_mail_move(
    local_id: i64,
    target: String,
    app_handle: tauri::AppHandle,
) -> Result<Incoming, String> {
    let op = format!("move-{local_id}");
    trace(&op, "local_start");
    let item = enqueue(
        &mut open_cache(&cache_path(&app_handle)?)?,
        local_id,
        &target,
    )?;
    trace(&op, "sqlite_commit");
    let _ = app_handle.emit("new-email", &item);
    WAKE.notify_one();
    Ok(item)
}

#[tauri::command(async)]
pub(super) fn mail_move_recovery_status(
    app_handle: tauri::AppHandle,
) -> Result<Vec<serde_json::Value>, String> {
    let db = open_cache(&cache_path(&app_handle)?)?;
    let mut s = db
        .prepare("SELECT id,mail_id,phase,attempts FROM move_jobs")
        .map_err(err)?;
    s.query_map([],|r|Ok(serde_json::json!({"id":r.get::<_,i64>(0)?,"mailId":r.get::<_,i64>(1)?,"phase":r.get::<_,String>(2)?,"attempts":r.get::<_,i64>(3)?}))).map_err(err)?.collect::<Result<_,_>>().map_err(err)
}

struct Job {
    id: i64,
    mail: i64,
    account: String,
    folder: String,
    v: u32,
    uid: u32,
    target: String,
    phase: String,
    dest: Option<u32>,
    first: Option<u32>,
    fingerprint: Option<Vec<u8>>,
}
fn next(db: &Connection) -> Result<Option<Job>, String> {
    next_at(db,None)
}
fn next_at(db:&Connection,now:Option<i64>)->Result<Option<Job>,String>{
    db.query_row("SELECT j.id,l.id,l.account,l.folder,l.validity,l.uid,j.target,j.phase,j.dest_validity,j.first_uid,j.fingerprint FROM move_jobs j JOIN local_mail l ON l.id=j.mail_id WHERE phase!='review' AND due<=coalesce(?1,unixepoch()) ORDER BY due,j.id LIMIT 1",[now],|r|Ok(Job{id:r.get(0)?,mail:r.get(1)?,account:r.get(2)?,folder:r.get(3)?,v:r.get(4)?,uid:r.get(5)?,target:r.get(6)?,phase:r.get(7)?,dest:r.get(8)?,first:r.get(9)?,fingerprint:r.get(10)?})).optional().map_err(err)
}
fn bind(db: &mut Connection, j: &Job, v: u32, u: u32) -> Result<Option<i64>, String> {
    if v == 0 || u == 0 {
        return Err("Invalid COPYUID".into());
    }
    let tx = db.transaction_with_behavior(Immediate).map_err(err)?;
    let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM move_jobs j JOIN local_mail l ON l.id=j.mail_id WHERE j.id=?1 AND j.phase IN ('dispatch','verify') AND j.dest_validity=?2 AND j.first_uid<=?3 AND l.folder=?4 AND l.validity=?5 AND l.uid=?6 AND NOT EXISTS(SELECT 1 FROM mailbox_epochs WHERE account=l.account AND folder=j.target AND validity<>?2))",params![j.id,v,u,j.folder,j.v,j.uid],|r|r.get(0)).map_err(err)?;
    if !valid {
        return Err("Stale server confirmation".into());
    }
    let a = &j.account;
    let t = &j.target;
    let f = &j.folder;
    let old = header(&tx, j.mail)?;
    let prior: Option<i64> = tx
        .query_row(
            "SELECT id FROM local_mail WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
            params![a, t, v, u],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    if let Some(other) = prior {
        // A concurrently indexed destination may already exist. Preserve labels
        // before removing it; never displace another user's pending intent
        // (the FK rejects that case).
        if other != j.mail {
            tx.execute(
                "INSERT OR IGNORE INTO mail_labels(mail_id,label_id) SELECT ?1,label_id FROM mail_labels WHERE mail_id=?2",
                params![j.mail, other],
            )
            .map_err(err)?;
            tx.execute("DELETE FROM local_mail WHERE id=?", [other])
                .map_err(err)?;
        }
    }
    tx.execute(
        "INSERT OR IGNORE INTO retired_locations VALUES(?1,?2,?3,?4)",
        params![a, f, j.v, j.uid],
    )
    .map_err(err)?;
    tx.execute(
        "INSERT OR IGNORE INTO missing_mail_locations VALUES(?1,?2,?3,?4)",
        params![a, f, j.v, j.uid],
    )
    .map_err(err)?;
    tx.execute("DELETE FROM missing_mail_locations WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![a,t,v,u]).map_err(err)?;
    tx.execute(
        "UPDATE local_mail SET folder=?2,validity=?3,uid=?4,revision=revision+1 WHERE id=?1",
        params![j.mail, t, v, u],
    )
    .map_err(err)?;
    tx.execute("UPDATE sent_links SET folder=?5,validity=?6,uid=?7 WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![a,f,j.v,j.uid,t,v,u]).map_err(err)?;
    // Keep immutable originals and document IDs. Reuse an already indexed
    // destination and fill only missing components.
    for (table, cols) in [
        (
            "headers",
            "json_set(payload,'$.folder',?5,'$.validity',?6,'$.uid',?7,'$.key',?6||':'||?7),date_utc",
        ),
        ("bodies", "payload"),
        ("mail_body_segments", "parser_version,payload"),
        ("remote_message_structure", "structure"),
        (
            "remote_mime_parts",
            "section,mime_type,filename,disposition,transfer_encoding,charset,encoded_size,is_attachment",
        ),
        ("mail_thread_keys", "thread_key"),
        ("mail_locations", "message_id"),
    ] {
        tx.execute(&format!("INSERT OR IGNORE INTO {table} SELECT account,?5,?6,?7,{cols} FROM {table} WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4"),params![a,f,j.v,j.uid,t,v,u]).map_err(err)?;
    }
    tx.execute("DELETE FROM move_jobs WHERE id=?", [j.id])
        .map_err(err)?;
    if let Some(target) = old.local_folder.filter(|x| x != t) {
        tx.execute(
            "INSERT INTO move_jobs(mail_id,target,phase) VALUES(?1,?2,'queued')",
            params![j.mail, target],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(prior)
}

fn copy_uid(code: &ResponseCode<'_>, uid: u32) -> Option<(u32, u32)> {
    let ResponseCode::CopyUid(v, src, dst) = code else {
        return None;
    };
    match (src.as_slice(), dst.as_slice()) {
        ([UidSetMember::Uid(from)], [UidSetMember::Uid(to)])
            if *from == uid && *to > 0 && *v > 0 =>
        {
            Some((*v, *to))
        }
        _ => None,
    }
}

async fn fingerprint(s: &mut Session, u: u32) -> Result<Vec<u8>, String> {
    let mut stream = s
        .uid_fetch(u.to_string(), "(UID RFC822.SIZE BODY.PEEK[HEADER])")
        .await
        .map_err(err)?;
    let mut result = None;
    while let Some(item) = stream.try_next().await.map_err(err)? {
        if item.uid == Some(u) {
            if let (Some(bytes), Some(size)) = (item.header(), item.size) {
                if !bytes.is_empty() {
                    let mut key = size.to_be_bytes().to_vec();
                    key.extend_from_slice(bytes);
                    result = Some(key);
                }
            }
        }
    }
    result.ok_or_else(|| "No source fingerprint".into())
}

fn dispatch(db: &Connection, j: &Job, v: u32, first: u32, key: &[u8]) -> Result<(), String> {
    let changed=db.execute("UPDATE move_jobs SET phase='dispatch',dest_validity=?3,first_uid=?4,fingerprint=?5 WHERE id=?1 AND target=?2 AND phase='queued'",params![j.id,j.target,v,first,key]).map_err(err)?;
    if changed != 1 {
        return Err("Intent superseded".into());
    }
    Ok(())
}

async fn run_job(path: &Path, j: &Job) -> Result<(u32, u32), String> {
    let (host, port, login): (String, u16, String) =
        serde_json::from_str(&j.account).map_err(err)?;
    let password = load_password(login.clone())?.ok_or("Keychain unavailable")?;
    let _slot = mail_sync::permit(&j.account, mail_sync::Lane::Action).await?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(err)?;
    let tls = TlsConnector::new()
        .connect(host.as_str(), tcp.compat())
        .await
        .map_err(err)?;
    let mut s = Client::new(tls)
        .login(&login, &password)
        .await
        .map_err(|(e, _)| err(e))?;
    let target = &j.target;
    if protected(target) {
        return Err("Protected destination".into());
    }
    if j.phase != "queued" {
        // A lost tagged response is not proof of failure. Require unchanged
        // epochs, absent source and precisely one new matching destination.
        if s.examine(&j.folder).await.map_err(err)?.uid_validity != Some(j.v) {
            return Err("UIDVALIDITY".into());
        }
        if s.uid_search(format!("UID {}", j.uid))
            .await
            .map_err(err)?
            .contains(&j.uid)
        {
            return Err("Source present".into());
        }
        let v = s
            .examine(target)
            .await
            .map_err(err)?
            .uid_validity
            .ok_or("UIDVALIDITY")?;
        if Some(v) != j.dest {
            return Err("UIDVALIDITY".into());
        }
        let first = j.first.ok_or("Missing destination lower bound")?;
        let ids = s.uid_search(format!("UID {first}:*")).await.map_err(err)?;
        if ids.len() > 100 {
            return Err("Too many candidates".into());
        }
        let mut found = None;
        for u in ids.into_iter().filter(|u| *u >= first) {
            if Some(&fingerprint(&mut s, u).await?) == j.fingerprint.as_ref() {
                if found.is_some() {
                    return Err("Ambiguous destination".into());
                }
                found = Some((v, u));
            }
        }
        return found.ok_or("Not yet confirmed".into());
    }
    let mut allowed = false;
    let mut junk = (false, false);
    {
        let mut names = s.list(Some(""), Some("*")).await.map_err(err)?;
        while let Some(n) = names.try_next().await.map_err(err)? {
            let attrs = format!("{:?}", n.attributes()).to_lowercase();
            if n.name() == j.folder {
                junk.0 = attrs.contains("junk")
            }
            if n.name() == target {
                junk.1 = attrs.contains("junk");
                allowed = !attrs.contains("trash") && !attrs.contains("noselect")
            }
        }
    }
    if !allowed || !s.capabilities().await.map_err(err)?.has_str("MOVE") {
        return Err("Unavailable MOVE".into());
    }
    let dest = s.examine(target).await.map_err(err)?;
    let dest_v = dest.uid_validity.ok_or("UIDVALIDITY")?;
    if mail_sync::epoch(&open_cache(path)?, &j.account, target, dest_v)? {
        // Do not issue MOVE through a mailbox reset in the same attempt.
        return Err("Destination refreshed".into());
    }
    if s.select(&j.folder).await.map_err(err)?.uid_validity != Some(j.v) {
        return Err("UIDVALIDITY".into());
    }
    let key = fingerprint(&mut s, j.uid).await?;
    if junk.0 != junk.1 {
        let flags = if junk.1 {
            ["-FLAGS.SILENT ($NotJunk)", "+FLAGS.SILENT ($Junk)"]
        } else {
            ["-FLAGS.SILENT ($Junk)", "+FLAGS.SILENT ($NotJunk)"]
        };
        for flag in flags {
            let mut items = s.uid_store(j.uid.to_string(), flag).await.map_err(err)?;
            while items.try_next().await.map_err(err)?.is_some() {}
        }
    }
    let command = format!(
        "UID MOVE {} \"{}\"",
        j.uid,
        target.replace('\\', "\\\\").replace('"', "\\\"")
    );
    dispatch(
        &open_cache(path)?,
        j,
        dest.uid_validity.ok_or("UIDVALIDITY")?,
        dest.uid_next.ok_or("UIDNEXT")?,
        &key,
    )?;
    trace(&format!("move-{}", j.mail), "imap_move");
    let result = move_response(&mut s, &command, j.uid).await?;
    if Some(result.0) != dest.uid_validity || Some(result.1) < dest.uid_next {
        return Err("UIDVALIDITY".into());
    }
    Ok(result)
}

async fn move_response<T>(
    s: &mut async_imap::Session<T>,
    command: &str,
    uid: u32,
) -> Result<(u32, u32), String>
where
    T: futures_util::io::AsyncRead + futures_util::io::AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    let tag = s.run_command(command).await.map_err(err)?;
    let mut binding = None;
    while let Some(reply) = s.read_response().await {
        let reply = reply.map_err(err)?;
        match reply.parsed() {
            Response::Data {
                status: Status::Ok,
                code: Some(code),
                ..
            } => {
                binding = copy_uid(code, uid).or(binding);
            }
            Response::Done {
                tag: t,
                status,
                code,
                ..
            } if t == &tag => {
                if *status != Status::Ok {
                    return Err("MOVE rejected".into());
                }
                return code
                    .as_ref()
                    .and_then(|c| copy_uid(c, uid))
                    .or(binding)
                    .ok_or("Verify UID".into());
            }
            _ => {}
        }
    }
    Err("Missing tagged response".into())
}

fn retry(db: &Connection, j: &Job, permanent: bool) -> Result<(), String> {
    db.execute("UPDATE move_jobs SET phase=CASE WHEN ?2 OR (phase!='queued' AND attempts>=8) THEN 'review' WHEN phase='dispatch' THEN 'verify' ELSE phase END,attempts=attempts+1,due=unixepoch()+min(900,2 << min(attempts,9)) WHERE id=?1 AND target=?3",params![j.id,permanent,j.target]).map_err(err)?;
    db.execute(
        "UPDATE local_mail SET revision=revision+1 WHERE id=?",
        [j.mail],
    )
    .map_err(err)?;
    Ok(())
}
pub(super) async fn mail_move_worker(app: tauri::AppHandle) {
    let Ok(path) = cache_path(&app) else { return };
    loop {
        let Ok(Some(j)) = open_cache(&path).and_then(|db| next(&db)) else {
            tokio::select! {_=WAKE.notified()=>{},_=tokio::time::sleep(Duration::from_secs(2))=>{}}
            continue;
        };
        let op = format!("move-{}", j.mail);
        trace(&op, "dequeue");
        let result = tokio::time::timeout(Duration::from_secs(60), run_job(&path, &j))
            .await
            .unwrap_or_else(|_| Err("timeout".into()));
        let Ok(mut db) = open_cache(&path) else {
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };
        match result.and_then(|(v, u)| bind(&mut db, &j, v, u)) {
            Ok(other) => {
                trace(&op, "confirmed");
                if let Some(id) = other {
                    let _ = app.emit("mail-retired", id);
                }
            }
            Err(e) => {
                if retry(
                    &db,
                    &j,
                    matches!(
                        e.as_str(),
                        "UIDVALIDITY"
                            | "Unavailable MOVE"
                            | "Protected destination"
                            | "MOVE rejected"
                            | "Ambiguous destination"
                    ),
                )
                .is_err()
                {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
        if let Ok(mut item) = header(&db, j.mail) {
            item.account = j.account;
            item.trace_id = Some(op);
            let _ = app.emit("new-email", item);
        }
    }
}
pub(super) fn serial() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ACCOUNT: &str = r#"["imap.example.test",993,"alex"]"#;
    fn fixture(db: &Connection, uid: u32) -> i64 {
        let raw = serde_json::json!({"account":ACCOUNT,"folder":"INBOX","validity":5,"uid":uid,"key":"k","sender":"test","address":"x@example.test","subject":"fixture","date":"","message_id":"<same@example.test>","unread":true,"starred":false});
        db.execute(
            "INSERT INTO headers VALUES(?1,'INBOX',5,?2,?3,100)",
            params![ACCOUNT, uid, raw.to_string()],
        )
        .unwrap();
        db.query_row("SELECT id FROM local_mail WHERE uid=?", [uid], |r| r.get(0))
            .unwrap()
    }
    fn memory() -> Connection {
        open_cache(Path::new(":memory:")).unwrap()
    }
    #[test]
    fn offline_header_only_move_resists_late_flags_and_expunge() {
        let mut db = memory();
        let id = fixture(&db, 4);
        let other = fixture(&db, 5);
        assert_ne!(id, other);
        assert!(enqueue(&mut db, id, "Trash").is_err());
        let row = enqueue(&mut db, id, "Orders").unwrap();
        assert_eq!(row.folder, "INBOX");
        assert_eq!(row.local_folder.as_deref(), Some("Orders"));
        db.execute(
            "INSERT INTO missing_mail_locations VALUES(?1,'INBOX',5,4)",
            [ACCOUNT],
        )
        .unwrap();
        db.execute(
            "UPDATE headers SET payload=json_set(payload,'$.starred',json('true')) WHERE uid=4",
            [],
        )
        .unwrap();
        let moved = header(&db, id).unwrap();
        assert!(moved.starred);
        assert_eq!(moved.local_folder.as_deref(), Some("Orders"));
        assert_eq!(
            header(&db, other).unwrap().local_folder.as_deref(),
            Some("INBOX")
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM local_headers", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            2
        );
    }
    #[test]
    fn bind_preserves_labels_and_merges_prior_destination_labels() {
        let mut db = memory();
        let mail = fixture(&db, 4);
        let label_a: i64 = {
            db.execute("INSERT INTO labels(name,color) VALUES('A','#111111')", [])
                .unwrap();
            db.last_insert_rowid()
        };
        let label_b: i64 = {
            db.execute("INSERT INTO labels(name,color) VALUES('B','#222222')", [])
                .unwrap();
            db.last_insert_rowid()
        };
        db.execute(
            "INSERT INTO mail_labels(mail_id,label_id) VALUES(?1,?2)",
            params![mail, label_a],
        )
        .unwrap();
        let raw = serde_json::json!({"account":ACCOUNT,"folder":"Orders","validity":9,"uid":55,"key":"9:55","sender":"test","address":"y@example.test","subject":"destination","date":"","message_id":"<dest@example.test>","unread":true,"starred":false});
        db.execute(
            "INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'Orders',9,55,?2,100)",
            params![ACCOUNT, raw.to_string()],
        )
        .unwrap();
        let prior: i64 = db
            .query_row(
                "SELECT id FROM local_mail WHERE account=?1 AND folder='Orders' AND validity=9 AND uid=55",
                [ACCOUNT],
                |r| r.get(0),
            )
            .unwrap();
        db.execute(
            "INSERT INTO mail_labels(mail_id,label_id) VALUES(?1,?2)",
            params![prior, label_b],
        )
        .unwrap();
        enqueue(&mut db, mail, "Orders").unwrap();
        db.execute(
            "UPDATE move_jobs SET phase='dispatch',dest_validity=9,first_uid=55 WHERE mail_id=?1",
            [mail],
        )
        .unwrap();
        let job = next(&db).unwrap().unwrap();
        let removed = bind(&mut db, &job, 9, 55).unwrap();
        assert_eq!(removed, Some(prior));
        assert_eq!(
            db.query_row("SELECT count(*) FROM local_mail WHERE id=?1", [prior], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        let (folder, validity, uid): (String, i64, i64) = db
            .query_row(
                "SELECT folder,validity,uid FROM local_mail WHERE id=?1",
                [mail],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((folder.as_str(), validity, uid), ("Orders", 9, 55));
        let labels: Vec<i64> = {
            let mut stmt = db
                .prepare(
                    "SELECT label_id FROM mail_labels WHERE mail_id=?1 ORDER BY label_id",
                )
                .unwrap();
            let rows = stmt.query_map([mail], |r| r.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        };
        assert_eq!(labels, vec![label_a, label_b]);
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn restart_before_and_after_dispatch() {
        let path = std::env::temp_dir().join(format!(
            "barabachka-move-{}-{}.db",
            std::process::id(),
            serial()
        ));
        let mut db = open_cache(&path).unwrap();
        let id = fixture(&db, 9);
        let start = std::time::Instant::now();
        enqueue(&mut db, id, "A").unwrap();
        println!("fixture_enqueue_us={}", start.elapsed().as_micros());
        let j = next(&db).unwrap().unwrap();
        let before:i64=db.query_row("SELECT unixepoch()",[],|r|r.get(0)).unwrap();
        retry(&db, &j, false).unwrap();
        let due:i64=db.query_row("SELECT due FROM move_jobs WHERE id=?1",[j.id],|r|r.get(0)).unwrap();
        assert!(due>=before+2);
        drop(db);
        let db = open_cache(&path).unwrap();
        // Reopening a real database may take longer than the retry delay.
        assert!(next_at(&db,Some(due-1)).unwrap().is_none());
        let j=next_at(&db,Some(due)).unwrap().unwrap();
        assert_eq!(j.phase, "queued");
        dispatch(&db, &j, 77, 5, b"fingerprint").unwrap();
        drop(db);
        let db = open_cache(&path).unwrap();
        let j = next_at(&db,Some(due)).unwrap().unwrap();
        assert_eq!(j.phase, "dispatch");
        assert!(dispatch(&db, &j, 77, 5, b"fingerprint").is_err());
        retry(&db, &j, false).unwrap();
        assert_eq!(
            header(&db, id).unwrap().sync_status.as_deref(),
            Some("verify")
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn sequence_preserves_identity_and_cached_content() {
        let mut db = memory();
        let id = fixture(&db, 3);
        db.execute("INSERT INTO bodies VALUES(?1,'INBOX',5,3,'{}')", [ACCOUNT])
            .unwrap();
        db.execute(
            "INSERT INTO mail_messages(id,account,raw) VALUES('doc',?1,X'0001')",
            [ACCOUNT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mail_locations VALUES(?1,'INBOX',5,3,'doc')",
            [ACCOUNT],
        )
        .unwrap();
        enqueue(&mut db, id, "A").unwrap();
        let j = next(&db).unwrap().unwrap();
        enqueue(&mut db, id, "B").unwrap();
        assert!(dispatch(&db, &j, 55, 1, b"k").is_err());
        let j = next(&db).unwrap().unwrap();
        dispatch(&db, &j, 55, 1, b"k").unwrap();
        enqueue(&mut db, id, "C").unwrap();
        assert!(bind(&mut db, &j, 56, 2).is_err());
        bind(&mut db, &j, 55, 2).unwrap();
        assert!(bind(&mut db, &j, 55, 2).is_err());
        let h = header(&db, id).unwrap();
        assert_eq!(
            (
                h.folder.as_str(),
                h.uid,
                h.validity,
                h.local_folder.as_deref()
            ),
            ("B", 2, 55, Some("C"))
        );
        let j = next(&db).unwrap().unwrap();
        assert_eq!((j.folder.as_str(), j.uid, j.target.as_str()), ("B", 2, "C"));
        dispatch(&db, &j, 77, 1, b"k").unwrap();
        bind(&mut db, &j, 77, 20).unwrap();
        assert!(next(&db).unwrap().is_none());
        assert_eq!(header(&db, id).unwrap().uid, 20);
        assert_eq!(
            db.query_row("SELECT count(*) FROM local_headers", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(db.query_row("SELECT message_id FROM local_headers JOIN bodies USING(account,folder,validity,uid) JOIN mail_locations USING(account,folder,validity,uid)",[],|r|r.get::<_,String>(0)).unwrap(),"doc");
    }
    #[test]
    fn uidvalidity_quarantines_old_generation_without_deleting_it() {
        let mut db = memory();
        let id = fixture(&db, 1);
        let other = fixture(&db, 2);
        enqueue(&mut db, id, "B").unwrap();
        assert!(mail_sync::epoch(&db, ACCOUNT, "INBOX", 9).unwrap());
        assert!(header(&db, other).is_err());
        assert_eq!(header(&db, id).unwrap().uid, 1);
        retry(&db, &next(&db).unwrap().unwrap(), true).unwrap();
        assert_eq!(
            header(&db, id).unwrap().sync_status.as_deref(),
            Some("review")
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM headers", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }
    #[tokio::test]
    async fn wire_move_requires_tagged_success_and_matching_copyuid() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        for (reply, expected) in [
            (
                "* OK [COPYUID 9 12 70] moved\r\n* 2 EXPUNGE\r\nTAG OK done\r\n",
                Some((9, 70)),
            ),
            ("TAG OK [COPYUID 9 12 71] done\r\n", Some((9, 71))),
            ("* OK [COPYUID 9 12 70] moved\r\n", None),
            ("TAG OK [COPYUID 9 11 70] done\r\n", None),
            ("TAG OK done\r\n", None),
            ("TAG NO denied\r\n", None),
        ] {
            let (client, server) = tokio::io::duplex(2048);
            let fake = tokio::spawn(async move {
                let mut io = BufReader::new(server);
                for response in ["TAG OK login\r\n", reply] {
                    let mut command = String::new();
                    io.read_line(&mut command).await.unwrap();
                    let (tag, command) = command.split_once(' ').unwrap();
                    assert!(command.starts_with("LOGIN ") || command == "UID MOVE 12 \"Work\"\r\n");
                    io.write_all(response.replace("TAG", tag).as_bytes())
                        .await
                        .unwrap();
                }
            });
            let mut session = Client::new(client.compat())
                .login("test", "fixture")
                .await
                .unwrap();
            let result = move_response(&mut session, "UID MOVE 12 \"Work\"", 12).await;
            fake.await.unwrap();
            assert_eq!(result.ok(), expected);
        }
    }
    #[test]
    fn copyuid_must_identify_exact_source() {
        let code =
            ResponseCode::CopyUid(7, vec![UidSetMember::Uid(12)], vec![UidSetMember::Uid(5)]);
        assert_eq!(copy_uid(&code, 11), None);
        assert_eq!(copy_uid(&code, 12), Some((7, 5)));
    }
    #[test]
    fn equal_date_pages_keep_their_boundary_after_move() {
        let mut db = memory();
        let ids = (1..=5).map(|u| fixture(&db, u)).collect::<Vec<_>>();
        let first = folder_page(&db, ACCOUNT, "INBOX", None, Some(2)).unwrap();
        assert_eq!(
            first.items.iter().map(|h| h.local_id).collect::<Vec<_>>(),
            [ids[4], ids[3]]
        );
        enqueue(&mut db, ids[3], "Work").unwrap();
        let second = folder_page(&db, ACCOUNT, "INBOX", first.next_cursor, Some(2)).unwrap();
        assert_eq!(
            second.items.iter().map(|h| h.local_id).collect::<Vec<_>>(),
            [ids[2], ids[1]]
        );
        let last = folder_page(&db, ACCOUNT, "INBOX", second.next_cursor, Some(2)).unwrap();
        assert_eq!(last.items[0].local_id, ids[0]);
        assert!(last.next_cursor.is_none());
        assert_eq!(
            folder_page(&db, ACCOUNT, "Work", None, None).unwrap().items[0].local_id,
            ids[3]
        );
    }
    #[test]
    fn legacy_claims_are_archived_without_automatic_replay() {
        let db = memory();
        fixture(&db, 3);
        fixture(&db, 4);
        db.execute_batch("DROP VIEW local_headers;DROP TRIGGER local_insert;DROP TRIGGER local_update;DROP TABLE move_jobs;DROP TABLE local_mail;DROP TABLE legacy_moves;DROP TABLE mailbox_epochs;DROP TABLE retired_locations;DROP TABLE smtp_envelopes;DROP TABLE sent_links; DELETE FROM storage_migrations WHERE version=17;PRAGMA user_version=16;").unwrap();
        for uid in [3, 4] {
            let payload = serde_json::json!({"host":"imap.example.test","port":993,"login":"alex","folder":"INBOX","validity":5,"uid":uid,"target":"Work"});
            let key = format!(
                "move-queue:{}",
                serde_json::json!(["alex", "INBOX", 5, uid])
            );
            db.execute(
                "INSERT INTO settings VALUES(?1,?2)",
                params![key, payload.to_string()],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO settings VALUES(?1,'{}')",
            [format!(
                "move-dispatch:{}",
                serde_json::json!([ACCOUNT, "INBOX", 5, 4])
            )],
        )
        .unwrap();
        db.execute(
            "INSERT INTO settings VALUES(?1,?2)",
            params![
                r#"local-move:["alex","INBOX",5,15]"#,
                r#"{"email":{"subject":"Legacy"},"target":"Work"}"#
            ],
        )
        .unwrap();
        let db = migrate(db).unwrap();
        assert_eq!(db.query_row("SELECT json_extract(payload,'$.subject') FROM local_headers WHERE uid=15 AND local_folder='Work'",[],|r|r.get::<_,String>(0)).unwrap(),"Legacy");
        assert_eq!(next(&db).unwrap().unwrap().uid, 3);
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM move_jobs WHERE phase='review'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM legacy_moves", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            4
        );
        assert_eq!(
            db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
    }
    #[test]
    fn crm_links_and_history_survive_move_bind() {
        let mut db = memory();
        let mail = fixture(&db, 4);
        let org = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
            inn: "7707083893".into(), name: Some("ООО Ромашка".into()), ..Default::default()
        }).unwrap();
        db.execute("INSERT INTO crm_local_organizations(local_id,organization_id,source) VALUES(?1,?2,'extraction')", params![mail, org.id]).unwrap();
        enqueue(&mut db, mail, "Orders").unwrap();
        db.execute("UPDATE move_jobs SET phase='dispatch',dest_validity=9,first_uid=55 WHERE mail_id=?1", [mail]).unwrap();
        let job = next(&db).unwrap().unwrap();
        bind(&mut db, &job, 9, 55).unwrap();
        let (folder, validity, uid): (String, i64, i64) = db.query_row("SELECT folder,validity,uid FROM local_mail WHERE id=?1", [mail], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((folder.as_str(), validity, uid), ("Orders", 9, 55));
        assert_eq!(db.query_row("SELECT organization_id FROM crm_local_organizations WHERE local_id=?1", [mail], |r| r.get::<_, i64>(0)).unwrap(), org.id);
        let accounts = [MailPageAccount { host: "imap.example.test".into(), port: 993, login: "alex".into() }];
        let page = crate::crm::entities::organization_history_page(&db, &accounts, org.id, None, 20).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].header.local_id, mail);
        assert_eq!(page.items[0].header.folder, "Orders");
        assert_eq!(page.items[0].header.validity, 9);
        assert_eq!(page.items[0].header.uid, 55);
        assert_eq!(page.items[0].header.account, ACCOUNT);
        assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

}
