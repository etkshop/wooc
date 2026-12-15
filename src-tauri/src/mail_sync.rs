//! Lightweight synchronization of mutable mailbox flags.
use super::{open_cache, Incoming};
use rusqlite::params;
use std::collections::HashSet;
use tauri::Emitter;

pub(super) async fn reconcile_flags<T>(session:&mut async_imap::Session<T>, db_path:&std::path::Path, account_key:&str, folder:&str, validity:u32, ids:&HashSet<u32>, task_token:&str, app_handle:&tauri::AppHandle)->Result<(),String>
where T: futures_util::io::AsyncRead + futures_util::io::AsyncWrite + Unpin + Send + std::fmt::Debug {
    // Reconcile mutable flags independently of immutable message indexing.
    let mut flag_changes=Vec::new();
    let snapshot={
        let db=open_cache(db_path)?;
        let mut stmt=db.prepare("SELECT uid,coalesce(json_extract(payload,'$.starred'),0),coalesce(json_extract(payload,'$.unread'),0) FROM headers WHERE account=?1 AND folder=?2 AND validity=?3").map_err(|e|e.to_string())?;
        let rows=stmt.query_map(params![account_key,folder,validity],|r|Ok((r.get::<_,u32>(0)?,r.get::<_,bool>(1)?,r.get::<_,bool>(2)?))).map_err(|e|e.to_string())?;
        rows.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?
    };
    let flagged=session.uid_search("FLAGGED").await.map_err(|e|format!("UID SEARCH FLAGGED: {}",e))?;
    let unseen=session.uid_search("UNSEEN").await.map_err(|e|format!("UID SEARCH UNSEEN: {}",e))?;
    {
        for row in snapshot {
            let (uid,starred,unread)=row;
            if !ids.contains(&uid){continue;}
            let remote_starred=flagged.contains(&uid);
            let remote_unread=unseen.contains(&uid);
            if starred!=remote_starred {flag_changes.push((uid,"starred",starred,remote_starred));}
            if unread!=remote_unread {flag_changes.push((uid,"unread",unread,remote_unread));}
        }
    }
    if !flag_changes.is_empty(){
        let mut db=open_cache(db_path)?;
        let tx=db.transaction().map_err(|e|e.to_string())?;
        let mut changed=HashSet::new();
        for (uid,field,previous,value) in flag_changes {
            let count=tx.execute("UPDATE headers SET payload=json_set(payload,?5,json(?6)) WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4 AND coalesce(json_extract(payload,?5),0)=?7",params![account_key,folder,validity,uid,format!("$.{}",field),if value{"true"}else{"false"},previous]).map_err(|e|e.to_string())?;
            if count>0 {changed.insert(uid);}
        }
        let mut events=Vec::new();
        for uid in changed {
            let raw:String=tx.query_row("SELECT payload FROM headers WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![account_key,folder,validity,uid],|r|r.get(0)).map_err(|e|e.to_string())?;
            let mut item:Incoming=serde_json::from_str(&raw).map_err(|e|e.to_string())?;
            item.account=task_token.to_owned();
            item.preview.clear();
            events.push(item);
        }
        tx.commit().map_err(|e|e.to_string())?;
        for item in events {let _=app_handle.emit("mail-flags",item);}
    }

    Ok(())
}
