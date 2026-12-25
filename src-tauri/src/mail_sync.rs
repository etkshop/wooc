//! Lightweight synchronization of mutable mailbox flags.
use super::open_cache;
use rusqlite::params;
use std::collections::HashSet;
use tauri::Emitter;

pub(super) async fn reconcile_flags<T>(
    session: &mut async_imap::Session<T>,
    db_path: &std::path::Path,
    account_key: &str,
    folder: &str,
    validity: u32,
    ids: &HashSet<u32>,
    _task_token: &str,
    app_handle: &tauri::AppHandle,
) -> Result<(), String>
where
    T: futures_util::io::AsyncRead + futures_util::io::AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    // Reconcile mutable flags independently of immutable message indexing.
    let mut flag_changes = Vec::new();
    let snapshot = {
        let db = open_cache(db_path)?;
        let mut stmt=db.prepare("SELECT h.uid,coalesce(json_extract(h.payload,'$.starred'),0),coalesce(json_extract(h.payload,'$.unread'),0),coalesce(json_extract(h.payload,'$.answered'),0),m.uid IS NOT NULL FROM headers h JOIN local_mail l USING(account,folder,validity,uid) LEFT JOIN missing_mail_locations m USING(account,folder,validity,uid) WHERE h.account=?1 AND h.folder=?2 AND h.validity=?3 AND l.id NOT IN (SELECT mail_id FROM move_jobs)").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map(params![account_key, folder, validity], |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    // Record only differences; preserve headers, bodies and raw originals.
    // The caller supplies a successful UID SEARCH ALL for this UIDVALIDITY.
    let mut location_changes = Vec::new();
    // Avoid opening a write transaction on an unchanged mailbox.
    if snapshot
        .iter()
        .any(|&(uid, _, _, _, missing)| ids.contains(&uid) == missing)
    {
        let mut db = open_cache(db_path)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        for &(uid, _, _, _, missing) in &snapshot {
            let present = ids.contains(&uid);
            if present != missing {
                continue;
            }
            let changed=if present {
                tx.execute("DELETE FROM missing_mail_locations WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account_key,folder,validity,uid])
            }else{
                tx.execute("INSERT OR IGNORE INTO missing_mail_locations(account,folder,validity,uid) SELECT account,folder,validity,uid FROM headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account_key,folder,validity,uid])
            }.map_err(|e|e.to_string())?;
            if changed > 0 {
                location_changes.push(serde_json::json!({"uid":uid,"present":present}));
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    if !location_changes.is_empty() {
        let db = open_cache(db_path)?;
        for change in &location_changes {
            if change["present"] == true {
                local::publish(
                    &db,
                    app_handle,
                    account_key,
                    folder,
                    validity,
                    change["uid"].as_u64().unwrap() as u32,
                    "restored",
                )?;
            }
        }
        let _=app_handle.emit("mail-locations-changed",serde_json::json!({"account":account_key,"folder":folder,"validity":validity,"changes":location_changes}));
    }
    let flagged = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        session.uid_search("FLAGGED"),
    )
    .await
    .map_err(|_| "UID SEARCH FLAGGED timeout".to_string())?
    .map_err(|e| format!("UID SEARCH FLAGGED: {}", e))?;
    let unseen = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        session.uid_search("UNSEEN"),
    )
    .await
    .map_err(|_| "UID SEARCH UNSEEN timeout".to_string())?
    .map_err(|e| format!("UID SEARCH UNSEEN: {}", e))?;
    let answered = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        session.uid_search("ANSWERED"),
    )
    .await
    .map_err(|_| "UID SEARCH ANSWERED timeout".to_string())?
    .map_err(|e| format!("UID SEARCH ANSWERED: {}", e))?;
    {
        for row in snapshot {
            let (uid, starred, unread, was_answered, _) = row;
            if !ids.contains(&uid) {
                continue;
            }
            let remote_starred = flagged.contains(&uid);
            let remote_unread = unseen.contains(&uid);
            if was_answered != answered.contains(&uid) {
                flag_changes.push((uid, "answered", was_answered, answered.contains(&uid)));
            }
            if starred != remote_starred {
                flag_changes.push((uid, "starred", starred, remote_starred));
            }
            if unread != remote_unread {
                flag_changes.push((uid, "unread", unread, remote_unread));
            }
        }
    }
    if !flag_changes.is_empty() {
        let mut db = open_cache(db_path)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let mut changed = HashSet::new();
        for (uid, field, previous, value) in flag_changes {
            let count=tx.execute("UPDATE headers SET payload=json_set(payload,?5,json(?6)) WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND coalesce(json_extract(payload,?5),0)=?7",params![account_key,folder,validity,uid,format!("$.{}",field),if value{"true"}else{"false"},previous]).map_err(|e|e.to_string())?;
            if count > 0 {
                changed.insert(uid);
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        for uid in changed {
            local::publish(&db, app_handle, account_key, folder, validity, uid, "flags")?;
        }
    }

    Ok(())
}

use super::{Connection, local};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum Lane {
    Action,
    VisibleBody,
    VisibleDocument,
    Inbox,
    Active,
    Archive,
    Maintenance,
}
// Foreground work has a lifetime, not a permanent pause while a mail is selected.
// Background workers yield between jobs, never abandon a SQLite transaction.
static FOREGROUND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(super) struct Foreground;
pub(super) fn foreground() -> Foreground {
    FOREGROUND.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    Foreground
}
impl Drop for Foreground {
    fn drop(&mut self) {
        FOREGROUND.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}
pub(super) fn foreground_pending() -> bool {
    FOREGROUND.load(std::sync::atomic::Ordering::Acquire) != 0
}

// Live arrivals wake the existing archive listener immediately. This is only
// an in-memory priority hint: the durable headers/bodies still drive recovery.
type RecentKey = (String, String, u32, u32);
#[derive(Default)]
struct RecentWork {
    text: HashMap<RecentKey, std::time::Instant>,
    originals: HashMap<RecentKey, std::time::Instant>,
}
impl RecentWork {
    fn prune(&mut self) {
        let ttl=std::time::Duration::from_secs(120);
        self.text.retain(|_,at|at.elapsed()<ttl);
        self.originals.retain(|_,at|at.elapsed()<ttl);
    }
    fn arrival(&mut self,key:RecentKey) {
        let now=std::time::Instant::now();
        self.text.entry(key.clone()).or_insert(now);
        self.originals.entry(key).or_insert(now);
    }
    fn finish_text(&mut self,key:&RecentKey) {
        // Give original retention its own bounded priority window, once.
        // Reopening an already indexed text does not extend it indefinitely.
        if self.text.remove(key).is_some() {
            if let Some(at)=self.originals.get_mut(key) {
                *at=std::time::Instant::now();
            }
        }
    }
    fn for_folder(&self,account:&str,folder:&str,validity:u32,original:bool)->HashSet<u32> {
        let pending=if original {&self.originals}else{&self.text};
        pending.keys().filter(|(a,f,v,_)|a==account&&f==folder&&*v==validity).map(|(_,_,_,u)|*u).collect()
    }
    fn elsewhere(&self,account:&str,folder:&str)->bool {
        // Text always wins over original retention for the same account.
        let pending=if self.text.keys().any(|(a,_,_,_)|a==account){&self.text}else{&self.originals};
        pending.keys().any(|(a,_,_,_)|a==account)
          && !pending.keys().any(|(a,f,_,_)|a==account&&f==folder)
    }
}
static RECENT_WORK: LazyLock<Mutex<RecentWork>> = LazyLock::new(Default::default);
type WakeKey = (String,String);
static ARCHIVE_WAKE: LazyLock<Mutex<HashMap<WakeKey, std::sync::Weak<tokio::sync::Notify>>>> = LazyLock::new(Default::default);
pub(super) fn archive_wake(account:&str,folder:&str)->Arc<tokio::sync::Notify>{
    let mut slots=ARCHIVE_WAKE.lock().unwrap_or_else(|e|e.into_inner());
    slots.retain(|_,slot|slot.strong_count()>0);
    let key=(account.to_owned(),folder.to_owned());
    if let Some(slot)=slots.get(&key).and_then(|slot|slot.upgrade()){return slot;}
    let slot=Arc::new(tokio::sync::Notify::new());
    slots.insert(key,Arc::downgrade(&slot));
    slot
}
fn recent_work<R>(f:impl FnOnce(&mut RecentWork)->R)->R{
    let mut pending=RECENT_WORK.lock().unwrap_or_else(|e|e.into_inner());
    // Offline/deleted messages never prevent archive work forever.
    pending.prune();
    f(&mut pending)
}
pub(super) fn note_arrival(account:&str,folder:&str,validity:u32,uid:u32){
    recent_work(|pending|pending.arrival((account.into(),folder.into(),validity,uid)));
    archive_wake(account,folder).notify_one();
}
pub(super) fn finish_recent_text(account:&str,folder:&str,validity:u32,uid:u32){
    recent_work(|pending|pending.finish_text(&(account.into(),folder.into(),validity,uid)));
}
pub(super) fn finish_recent_original(account:&str,folder:&str,validity:u32,uid:u32){
    recent_work(|pending|{pending.originals.remove(&(account.into(),folder.into(),validity,uid));});
}
pub(super) fn recent_for_folder(account:&str,folder:&str,validity:u32)->HashSet<u32>{
    recent_work(|pending|pending.for_folder(account,folder,validity,false))
}
pub(super) fn recent_originals_for_folder(account:&str,folder:&str,validity:u32)->HashSet<u32>{
    recent_work(|pending|pending.for_folder(account,folder,validity,true))
}
pub(super) fn recent_elsewhere(account:&str,folder:&str)->bool{
    recent_work(|pending|pending.elsewhere(account,folder))
}
pub(super) fn recent_pending()->bool{
    recent_work(|pending|!pending.text.is_empty())
}
pub(super) fn background_yield()->bool{
    // Do not block MIME/CRM processing behind original retention: those workers
    // are needed to analyze originals that have already arrived.
    foreground_pending() || recent_pending()
}

#[cfg(test)]
mod priority_tests {
    use super::*;
    #[test]
    fn new_text_precedes_originals_and_originals_precede_other_archive_folders() {
        let mut work=RecentWork::default();
        let a=("account".to_string(),"INBOX".to_string(),1,7);
        let b=("account".to_string(),"Orders".to_string(),1,8);
        work.arrival(a.clone());
        work.arrival(b.clone());
        assert_eq!(work.for_folder("account","INBOX",1,false),HashSet::from([7]));
        work.text.remove(&a);
        assert!(work.elsewhere("account","INBOX"));
        assert!(!work.elsewhere("account","Orders"));
        work.text.remove(&b);
        assert_eq!(work.for_folder("account","INBOX",1,true),HashSet::from([7]));
        assert!(work.elsewhere("account","Archive"));
        assert!(!work.elsewhere("other","Archive"));
        work.originals.remove(&a);
        work.originals.remove(&b);
        assert!(!work.elsewhere("account","Archive"));
    }
    #[test]
    fn text_completion_renews_original_priority_once() {
        let mut work=RecentWork::default();
        let key=("account".to_string(),"INBOX".to_string(),1,7);
        let earlier=std::time::Instant::now()-std::time::Duration::from_secs(110);
        work.text.insert(key.clone(),earlier);
        work.originals.insert(key.clone(),earlier);
        work.finish_text(&key);
        let renewed=work.originals[&key];
        assert!(renewed>earlier);
        assert!(!work.text.contains_key(&key));
        work.finish_text(&key);
        assert_eq!(work.originals[&key],renewed);
    }
    #[test]
    fn expired_hints_do_not_block_archive_and_epochs_are_isolated() {
        let mut work=RecentWork::default();
        let key=("account".to_string(),"INBOX".to_string(),1,7);
        let old=std::time::Instant::now()-std::time::Duration::from_secs(121);
        work.text.insert(key.clone(),old);
        work.originals.insert(key,old);
        assert!(work.for_folder("account","INBOX",2,false).is_empty());
        work.prune();
        assert!(work.text.is_empty()&&work.originals.is_empty());
    }
}

// Only one expensive background analysis batch across the application.
// Never wait for this slot on an interactive path. Workers retry on their
// existing timers and the durable queues remain untouched.
static BACKGROUND_ANALYSIS: Mutex<()> = Mutex::new(());
pub(super) fn try_background_analysis() -> Option<std::sync::MutexGuard<'static, ()>> {
    if background_yield() { return None; }
    match BACKGROUND_ANALYSIS.try_lock() {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(err)) => Some(err.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

// Reserve capacity for interactive work even when backfill is saturated.
pub(super) async fn permit(account: &str, lane: Lane) -> Result<OwnedSemaphorePermit, String> {
    static LANES: LazyLock<Mutex<HashMap<(String, Lane), Arc<Semaphore>>>> =
        LazyLock::new(Default::default);
    let slots = LANES
        .lock()
        .map_err(|e| e.to_string())?
        .entry((account.into(), lane))
        .or_insert_with(|| Arc::new(Semaphore::new(if lane == Lane::Action { 2 } else { 1 })))
        .clone();
    slots.acquire_owned().await.map_err(|e| e.to_string())
}

pub(super) fn epoch(db: &Connection, a: &str, f: &str, v: u32) -> Result<bool, String> {
    let n=db.execute("INSERT INTO mailbox_epochs VALUES(?1,?2,?3) ON CONFLICT(account,folder) DO UPDATE SET validity=excluded.validity WHERE validity<>excluded.validity",params![a,f,v]).map_err(|e|e.to_string())?;
    if n == 0 {
        return Ok(false);
    }
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_mail WHERE account=?1 AND folder=?2 AND validity<>?3)",
        params![a, f, v],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

pub(super) async fn changed(
    s: &mut local::Session,
    path: &std::path::Path,
    a: &str,
    f: &str,
    v: u32,
    seq: &mut u64,
    qresync: bool,
    app: &tauri::AppHandle,
) -> Result<(), String> {
    use imap_proto::types::{AttributeValue as A, Response as R, Status};
    let modifier = if qresync { " VANISHED" } else { "" };
    let tag = s
        .run_command(format!(
            "UID FETCH 1:* (UID FLAGS MODSEQ) (CHANGEDSINCE {seq}{modifier})"
        ))
        .await
        .map_err(|e| e.to_string())?;
    let mut flags = Vec::new();
    let mut vanished = Vec::new();
    let mut highest = *seq;
    loop {
        let data = s
            .read_response()
            .await
            .ok_or("EOF")?
            .map_err(|e| e.to_string())?;
        match data.parsed() {
            R::Done { tag: t, status, .. } if *t == tag => {
                if *status != Status::Ok {
                    return Err("CHANGEDSINCE rejected".into());
                }
                break;
            }
            R::Vanished { uids, .. } => vanished.extend(uids.iter().cloned()),
            R::Fetch(_, attrs) => {
                let mut uid = None;
                let mut values = None;
                for attr in attrs {
                    match attr {
                        A::Uid(u) => uid = Some(*u),
                        A::ModSeq(n) => highest = highest.max(*n),
                        A::Flags(fs) => {
                            let has = |name: &str| fs.iter().any(|x| x.eq_ignore_ascii_case(name));
                            values = Some((!has("\\Seen"), has("\\Flagged"), has("\\Answered")))
                        }
                        _ => {}
                    }
                }
                if let (Some(u), Some(vals)) = (uid, values) {
                    flags.push((u, vals))
                }
            }
            _ => {}
        }
    }
    let mut db = open_cache(path)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut removed = Vec::new();
    for range in vanished {
        let mut stmt=tx.prepare("INSERT OR IGNORE INTO missing_mail_locations SELECT account,folder,validity,uid FROM local_mail WHERE account=?1 AND folder=?2 AND validity=?3 AND uid BETWEEN ?4 AND ?5 AND id NOT IN (SELECT mail_id FROM move_jobs) RETURNING uid").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map(params![a, f, v, range.start(), range.end()], |r| {
                r.get::<_, u32>(0)
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            removed.push(serde_json::json!({"uid":row.map_err(|e|e.to_string())?,"present":false}));
        }
    }
    for (u, (unread, star, answered)) in &flags {
        tx.execute("UPDATE headers SET payload=json_set(payload,'$.unread',json(?5),'$.starred',json(?6),'$.answered',json(?7)) WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![a,f,v,u,unread.to_string(),star.to_string(),answered.to_string()]).map_err(|e|e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    for (u, _) in flags {
        local::publish(&db, app, a, f, v, u, "flags")?;
    }
    if !removed.is_empty() {
        let _ = app.emit(
            "mail-locations-changed",
            serde_json::json!({"account":a,"folder":f,"validity":v,"changes":removed}),
        );
    }
    *seq = highest;
    Ok(())
}

// The listener tasks hold the only strong references. Removing the last
// mailbox for an account drops the authenticated socket as well.
type Parked = tokio::sync::Mutex<Option<local::Session>>;
#[derive(Default)]
pub(super) struct ArchivePool(Mutex<HashMap<String, std::sync::Weak<Parked>>>);
impl ArchivePool {
    pub(super) fn account(&self, key: &str) -> Result<Arc<Parked>, String> {
        let mut slots = self.0.lock().map_err(|e| e.to_string())?;
        slots.retain(|_, slot| slot.strong_count() > 0);
        if let Some(slot) = slots.get(key).and_then(|x| x.upgrade()) {
            return Ok(slot);
        }
        let slot = Arc::new(Parked::new(None));
        slots.insert(key.into(), Arc::downgrade(&slot));
        Ok(slot)
    }
}
pub(super) async fn archive_session(
    pool: &Parked,
    host: &str,
    port: u16,
    login: &str,
    password: &str,
) -> Result<local::Session, String> {
    use super::{Client, Duration, TcpStream, TlsConnector, TokioAsyncReadCompatExt};
    if let Some(session) = pool.lock().await.take() {
        return Ok(session);
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        let tcp = TcpStream::connect((host, port))
            .await
            .map_err(|e| e.to_string())?;
        let tls = TlsConnector::new()
            .connect(host, tcp.compat())
            .await
            .map_err(|e| e.to_string())?;
        Client::new(tls)
            .login(login, password)
            .await
            .map_err(|(e, _)| e.to_string())
    })
    .await
    .map_err(|_| "IMAP archive connection timeout".to_string())?
}
