//! Only 'queued' may enter SMTP. No timeout or restart requeues 'sending'.
use super::*;
use lettre::{Transport, address::Envelope};
use rusqlite::OptionalExtension;
use std::path::Path;
pub(super) static READY: tokio::sync::Notify = tokio::sync::Notify::const_new();
pub(super) static SENT: tokio::sync::Notify = tokio::sync::Notify::const_new();
fn err(e: impl ToString) -> String {
    e.to_string()
}

pub(super) fn save(
    db: &Connection,
    id: &str,
    key: &str,
    message: &lettre::Message,
    raw: &[u8],
) -> Result<(), String> {
    let envelope = message.envelope();
    let from = envelope.from().ok_or("Missing sender")?.to_string();
    let to = envelope
        .to()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES(?1,?2,?3,'queued')",params![id,key,raw]).map_err(err)?;
    db.execute(
        "INSERT INTO smtp_envelopes(operation_id,sender,recipients) VALUES(?1,?2,?3)",
        params![id, from, serde_json::json!(to).to_string()],
    )
    .map_err(err)?;
    Ok(())
}
fn claim(db: &Connection, id: &str) -> Result<bool, String> {
    db.execute(
        "UPDATE outgoing_operations SET status='sending',error=NULL WHERE operation_id=? AND status='queued'",
        [id],
    )
    .map(|n| n == 1)
    .map_err(err)
}
fn recover(db: &Connection) -> Result<(), String> {
    db.execute(
        "UPDATE outgoing_operations SET status='uncertain',error='SMTP: приложение завершилось до сохранения результата отправки. Повторная отправка заблокирована.' WHERE status='sending'",
        [],
    )
    .map_err(err)?;
    Ok(())
}

// Retrying a local acknowledgement write is safe; retrying send_raw is not.
// Keep the original result in memory while SQLite is temporarily busy.
fn persist_result(db:&Connection,id:&str,status:&str,error:Option<&str>)->Result<(),String>{
    for attempt in 0..3 {
        match db.execute(
            "UPDATE outgoing_operations SET status=?2,error=?3 WHERE operation_id=?1 AND status='sending'",
            params![id,status,error],
        ) {
            Ok(1)=>return Ok(()),
            Ok(_)=>{
                let saved:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM outgoing_operations WHERE operation_id=?1 AND status=?2)",params![id,status],|r|r.get(0)).map_err(err)?;
                return if saved {Ok(())}else{Err("Outgoing operation no longer in sending state".into())};
            },
            Err(e) if attempt<2 && matches!(e.sqlite_error_code(),Some(rusqlite::ErrorCode::DatabaseBusy|rusqlite::ErrorCode::DatabaseLocked))=>{
                std::thread::sleep(std::time::Duration::from_millis(100*(attempt+1) as u64));
            },
            Err(e)=>return Err(err(e)),
        }
    }
    Err("Could not persist SMTP result".into())
}

// A failed local acknowledgement must not be discarded while the process
// is alive. The SMTP outcome is kept separately from the durable send queue.
#[derive(Clone)]
struct PendingAck {
    id: String,
    status: &'static str,
    error: Option<String>,
}
fn persist_pending_ack(db:&Connection,pending:&mut Option<PendingAck>)->Result<Option<PendingAck>,String>{
    if let Some(ack)=pending.as_ref(){
        persist_result(db,&ack.id,ack.status,ack.error.as_deref())?;
    }
    Ok(pending.take())
}
fn flush_ack(db:&Connection,app:&tauri::AppHandle,pending:&mut Option<PendingAck>)->Result<(),String>{
    let Some(ack)=persist_pending_ack(db,pending)? else {return Ok(());};
    let _=app.emit("outgoing-operation-changed",&ack.id);
    if ack.status=="accepted" {
        let _=app.emit("smtp-accepted",&ack.id);
        SENT.notify_one();
    }
    Ok(())
}
fn process(path: &Path, app: &tauri::AppHandle, pending:&mut Option<PendingAck>) -> Result<bool, String> {
    let db = open_cache(path)?;
    if pending.is_some() {
        flush_ack(&db,app,pending)?;
        return Ok(true);
    }
    let row=db.query_row("SELECT operation_id,account_key,raw,sender,recipients FROM outgoing_operations JOIN smtp_envelopes USING(operation_id) WHERE status='queued' AND due<=unixepoch() ORDER BY created_at LIMIT 1",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Vec<u8>>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?))).optional().map_err(err)?;
    let Some((id, key, raw, from, to)) = row else {
        return Ok(false);
    };
    // Persist backoff before fallible Keychain/config operations. No network yet.
    db.execute("UPDATE smtp_envelopes SET due=unixepoch()+min(900,2 << min(attempts,9)),attempts=attempts+1 WHERE operation_id=?",[&id]).map_err(err)?;
    let prepared=(|| -> Result<_,String>{
    let config: String = db
        .query_row("SELECT payload FROM settings WHERE key=?", [&key], |r| {
            r.get(0)
        })
        .map_err(err)?;
    let config: SmtpConfig = serde_json::from_str(&config).map_err(err)?;
    if config.login != from {
        return Err("Sender settings changed".into());
    }
    let password = load_smtp_password(key)?.ok_or("Keychain unavailable")?;
    let transport = smtp_transport(&config, password)?;
    let to: Vec<String> = serde_json::from_str(&to).map_err(err)?;
    let envelope = Envelope::new(
        Some(from.parse().map_err(err)?),
        to.iter()
            .map(|s| s.parse())
            .collect::<Result<_, _>>()
            .map_err(err)?,
    )
    .map_err(err)?;
    Ok((transport,envelope))
    })();
    let (transport,envelope)=match prepared {
        Ok(value)=>value,
        Err(error)=>{
            db.execute("UPDATE outgoing_operations SET error=?2 WHERE operation_id=?1 AND status='queued'",params![id,format!("SMTP (до отправки): {error}")]).map_err(err)?;
            let _=app.emit("outgoing-operation-changed",&id);
            return Err(error);
        }
    };
    if !claim(&db, &id)? {
        return Ok(true);
    }
    let _=app.emit("outgoing-operation-changed",&id);
    local::trace(&id, "smtp_start");
    let (status,error) = match transport.send_raw(&envelope, &raw) {
        Ok(_) => ("accepted",None),
        // A transport error may occur after DATA; never automatically resend.
        Err(e) => ("uncertain",Some(format!("SMTP: {e}"))),
    };
    local::trace(&id, status);
    *pending=Some(PendingAck{id,status,error});
    flush_ack(&db,app,pending)?;
    Ok(true)
}

pub(super) async fn worker(app: tauri::AppHandle) {
    let Ok(path) = cache_path(&app) else { return };
    // The blocking worker owns the pending acknowledgement across retries.
    // No new SMTP operation starts until the previous outcome is persisted.
    let pending=std::sync::Arc::new(std::sync::Mutex::new(None));
    loop {
        let (p, a, ack) = (path.clone(), app.clone(),pending.clone());
        match tokio::task::spawn_blocking(move || {
            let mut pending=ack.lock().unwrap_or_else(|e|e.into_inner());
            process(&p,&a,&mut pending)
        }).await {
            Ok(Ok(true)) => continue,
            Ok(Err(_)) => log::warn!("SMTP preparation or local acknowledgement deferred"),
            _ => {}
        }
        tokio::select! {_=READY.notified()=>{},_=tokio::time::sleep(Duration::from_secs(5))=>{}}
    }
}
pub(super) fn startup(path: &Path) -> Result<(), String> {
    recover(&open_cache(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_ack_survives_write_failure_and_never_reenters_smtp() {
        let db=open_cache(Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES('ack','smtp:test',x'00','sending')",[]).unwrap();
        let mut pending=Some(PendingAck{id:"ack".into(),status:"accepted",error:None});
        db.execute_batch("PRAGMA query_only=ON;").unwrap();
        assert!(persist_pending_ack(&db,&mut pending).is_err());
        assert!(pending.is_some());
        db.execute_batch("PRAGMA query_only=OFF;").unwrap();
        assert!(!claim(&db,"ack").unwrap());
        assert!(persist_pending_ack(&db,&mut pending).unwrap().is_some());
        assert!(pending.is_none());
        assert_eq!(db.query_row("SELECT status FROM outgoing_operations WHERE operation_id='ack'",[],|r|r.get::<_,String>(0)).unwrap(),"accepted");
        assert!(!claim(&db,"ack").unwrap());
    }
    #[test]
    fn smtp_result_persistence_is_idempotent_and_cannot_requeue() {
        let db=open_cache(Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,error) VALUES('ack','smtp:test',x'00','queued','old preparation error')",[]).unwrap();
        assert!(claim(&db,"ack").unwrap());
        assert_eq!(db.query_row("SELECT error FROM outgoing_operations WHERE operation_id='ack'",[],|r|r.get::<_,Option<String>>(0)).unwrap(),None);
        persist_result(&db,"ack","accepted",None).unwrap();
        persist_result(&db,"ack","accepted",None).unwrap();
        assert!(persist_result(&db,"ack","uncertain",Some("late error")).is_err());
        recover(&db).unwrap();
        assert!(!claim(&db,"ack").unwrap());
        assert_eq!(db.query_row("SELECT status FROM outgoing_operations WHERE operation_id='ack'",[],|r|r.get::<_,String>(0)).unwrap(),"accepted");
    }
    #[test]
    fn restart_preserves_queued_and_terminal_operations() {
        let db = open_cache(Path::new(":memory:")).unwrap();
        for (id, status) in [
            ("queued", "queued"),
            ("inflight", "sending"),
            ("accepted", "accepted"),
            ("uncertain", "uncertain"),
        ] {
            db.execute(
                "INSERT INTO outgoing_operations(operation_id,account_key,raw,status) VALUES(?1,'smtp:test',x'00',?2)",
                params![id, status],
            ).unwrap();
        }
        recover(&db).unwrap();
        recover(&db).unwrap();
        for (id, expected) in [
            ("queued", "queued"),
            ("inflight", "uncertain"),
            ("accepted", "accepted"),
            ("uncertain", "uncertain"),
        ] {
            let status: String = db.query_row(
                "SELECT status FROM outgoing_operations WHERE operation_id=?",
                [id], |r| r.get(0),
            ).unwrap();
            assert_eq!(status, expected, "operation {id}");
        }
        assert!(!claim(&db, "inflight").unwrap());
        assert!(!claim(&db, "accepted").unwrap());
        assert!(!claim(&db, "uncertain").unwrap());
        assert!(claim(&db, "queued").unwrap());
        assert!(!claim(&db, "queued").unwrap());
    }

    #[test]
    fn restart_never_replays_uncertain_smtp() {
        let db = open_cache(Path::new(":memory:")).unwrap();
        let draft = OutgoingDraft {
            to: vec!["a@example.org".into()],
            cc: vec![],
            bcc: vec!["b@example.org".into()],
            subject: "test".into(),
            body: "test".into(),
            attachments: vec![],
            html: None,
            signature_id: None,
            in_reply_to: None,
            references: None,
        };
        let msg = build_outgoing("s@example.org", draft).unwrap();
        let tx = db.unchecked_transaction().unwrap();
        save(&tx, "a", "smtp:key", &msg, &msg.formatted()).unwrap();
        tx.commit().unwrap();
        recover(&db).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT json_array_length(recipients) FROM smtp_envelopes",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
        assert!(claim(&db, "a").unwrap());
        assert!(!claim(&db, "a").unwrap());
        recover(&db).unwrap();
        assert!(!claim(&db, "a").unwrap());
        assert_eq!(
            db.query_row("SELECT status FROM outgoing_operations", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "uncertain"
        );
    }
}
