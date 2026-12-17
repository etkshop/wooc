//! Lightweight synchronization of mutable mailbox flags.
use super::{Incoming, open_cache};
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
    task_token: &str,
    app_handle: &tauri::AppHandle,
) -> Result<(), String>
where
    T: futures_util::io::AsyncRead + futures_util::io::AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    // Reconcile mutable flags independently of immutable message indexing.
    let mut flag_changes = Vec::new();
    let snapshot = {
        let db = open_cache(db_path)?;
        let mut stmt=db.prepare("SELECT h.uid,coalesce(json_extract(h.payload,'$.starred'),0),coalesce(json_extract(h.payload,'$.unread'),0),coalesce(json_extract(h.payload,'$.answered'),0),m.uid IS NOT NULL FROM headers h LEFT JOIN missing_mail_locations m USING(account,folder,validity,uid) WHERE h.account=?1 AND h.folder=?2 AND h.validity=?3").map_err(|e|e.to_string())?;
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
        let _=app_handle.emit("mail-locations-changed",serde_json::json!({"account":task_token,"folder":folder,"validity":validity,"changes":location_changes}));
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
        let mut events = Vec::new();
        for uid in changed {
            let raw:String=tx.query_row("SELECT payload FROM headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account_key,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())?;
            let mut item: Incoming = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            item.account = task_token.to_owned();
            item.preview.clear();
            events.push(item);
        }
        tx.commit().map_err(|e| e.to_string())?;
        for item in events {
            let _ = app_handle.emit("mail-flags", item);
        }
    }

    Ok(())
}
