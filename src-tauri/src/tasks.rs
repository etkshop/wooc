//! Local, user-confirmed tasks. No automatic mail or status changes.
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{json,Value};

pub(super) const SCHEMA_VERSION:i64=32;
pub(super) fn migrate(mut db:Connection)->Result<Connection,String>{
    let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).map_err(err)?;
    if version>=SCHEMA_VERSION{return Ok(db);}
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let version:i64=tx.query_row("PRAGMA user_version",[],|r|r.get(0)).map_err(err)?;
    if version<SCHEMA_VERSION{
        tx.execute_batch("CREATE TABLE IF NOT EXISTS work_tasks(
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL CHECK(length(trim(title)) BETWEEN 1 AND 300),
            note TEXT NOT NULL DEFAULT '',
            organization_id INTEGER REFERENCES organizations(id),
            manager_id INTEGER REFERENCES crm_managers(id),
            source_message_id TEXT REFERENCES mail_messages(id),
            source_case_key TEXT,
            due_at INTEGER,
            remind_at INTEGER,
            reminder_ack_at INTEGER,
            status TEXT NOT NULL DEFAULT 'open' CHECK(status IN ('open','done','cancelled')),
            priority TEXT NOT NULL DEFAULT 'medium' CHECK(priority IN ('low','medium','high')),
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            completed_at INTEGER
        );
        CREATE INDEX IF NOT EXISTS work_tasks_status_due ON work_tasks(status,due_at,id);
        CREATE INDEX IF NOT EXISTS work_tasks_org ON work_tasks(organization_id,status);
        CREATE INDEX IF NOT EXISTS work_tasks_reminder ON work_tasks(status,reminder_ack_at,remind_at);
        CREATE INDEX IF NOT EXISTS work_tasks_case ON work_tasks(source_case_key);
        INSERT OR IGNORE INTO storage_migrations(version) VALUES(32);
        PRAGMA user_version=32;").map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(db)
}
fn err(e:impl std::fmt::Display)->String{e.to_string()}
fn now()->i64{std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64}
#[derive(Default,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub(super) struct TaskInput{
    id:Option<i64>,title:String,note:String,organization_id:Option<i64>,manager_id:Option<i64>,
    source_message_id:Option<String>,source_case_key:Option<String>,due_at:Option<i64>,remind_at:Option<i64>,priority:Option<String>,
}
#[derive(Default,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub(super) struct TaskFilter{
    status:Option<String>,organization_id:Option<i64>,manager_id:Option<i64>,query:Option<String>,offset:usize,limit:Option<usize>,
}
fn validate_date(v:Option<i64>)->Result<(),String>{
    if v.is_some_and(|x| !(1..=253402300799).contains(&x)){return Err("Некорректный срок".into());}Ok(())
}
fn save(db:&mut Connection,input:TaskInput,at:i64)->Result<i64,String>{
    let title=input.title.trim();let note=input.note.trim();
    if title.is_empty() || title.chars().count()>300 || note.chars().count()>8000{return Err("Название: 1–300 символов; заметка: до 8000".into());}
    let priority=input.priority.as_deref().unwrap_or("medium");
    if !matches!(priority,"low"|"medium"|"high"){return Err("Некорректный приоритет".into());}
    validate_date(input.due_at)?;validate_date(input.remind_at)?;
    if let (Some(remind),Some(due))=(input.remind_at,input.due_at){if remind>due{return Err("Напоминание позже срока задачи".into());}}
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let org=input.organization_id;
    if let Some(id)=org{
        let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL AND inn<>'0000000000')",[id],|r|r.get(0)).map_err(err)?;
        if !valid{return Err("Организация не найдена или архивирована".into());}
    }
    if let Some(id)=input.manager_id{
        let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM crm_managers WHERE id=?1 AND active=1)",[id],|r|r.get(0)).map_err(err)?;
        if !valid{return Err("Ответственный не найден или отключён".into());}
    }
    if let Some(id)=input.source_message_id.as_deref(){
        let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM mail_messages WHERE id=?1)",[id],|r|r.get(0)).map_err(err)?;
        if !valid{return Err("Исходное письмо не найдено".into());}
    }
    if input.source_case_key.as_ref().is_some_and(|v|v.is_empty()||v.chars().count()>1000){return Err("Некорректная ссылка на контрольный вопрос".into());}
    let id=if let Some(id)=input.id{
        let changed=tx.execute("UPDATE work_tasks SET title=?2,note=?3,organization_id=?4,manager_id=?5,due_at=?6,remind_at=?7,priority=?8,updated_at=?9,
            reminder_ack_at=CASE WHEN remind_at IS NOT ?7 THEN NULL ELSE reminder_ack_at END WHERE id=?1",
            params![id,title,note,org,input.manager_id,input.due_at,input.remind_at,priority,at]).map_err(err)?;
        if changed!=1{return Err("Задача не найдена".into());}id
    }else{
        tx.execute("INSERT INTO work_tasks(title,note,organization_id,manager_id,source_message_id,source_case_key,due_at,remind_at,priority,created_at,updated_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)",
            params![title,note,org,input.manager_id,input.source_message_id,input.source_case_key,input.due_at,input.remind_at,priority,at]).map_err(err)?;
        tx.last_insert_rowid()
    };
    tx.commit().map_err(err)?;Ok(id)
}
fn change_status(db:&Connection,id:i64,action:&str,at:i64)->Result<(),String>{
    let count=match action{
        "done"|"cancelled"=>db.execute("UPDATE work_tasks SET status=?2,completed_at=?3,updated_at=?3 WHERE id=?1 AND status='open'",params![id,action,at]),
        "reopen"=>db.execute("UPDATE work_tasks SET status='open',completed_at=NULL,reminder_ack_at=NULL,updated_at=?2 WHERE id=?1 AND status<>'open'",params![id,at]),
        "ack"=>db.execute("UPDATE work_tasks SET reminder_ack_at=?2,updated_at=?2 WHERE id=?1 AND status='open' AND remind_at<=?2",params![id,at]),
        _=>return Err("Неизвестное действие".into()),
    }.map_err(err)?;
    if count!=1{return Err("Задача отсутствует или её состояние изменилось".into());}Ok(())
}
fn list(db:&Connection,f:&TaskFilter,at:i64)->Result<Value,String>{
    let status=f.status.as_deref().unwrap_or("open");
    if !matches!(status,"all"|"open"|"done"|"cancelled"|"overdue"|"reminders"){return Err("Неизвестный фильтр задач".into());}
    let query=f.query.as_deref().unwrap_or("").trim().to_lowercase();
    let where_sql=" WHERE (?1='all' OR t.status=?1 OR (?1='overdue' AND t.status='open' AND t.due_at<?5) OR (?1='reminders' AND t.status='open' AND t.reminder_ack_at IS NULL AND t.remind_at<=?5))
       AND (?2 IS NULL OR t.organization_id=?2) AND (?3 IS NULL OR t.manager_id=?3)
       AND (?4='' OR instr(barabachka_lower(t.title || ' ' || t.note || ' ' || coalesce(o.name,'')),?4)>0)";
    let base=" FROM work_tasks t LEFT JOIN organizations o ON o.id=t.organization_id LEFT JOIN crm_managers m ON m.id=t.manager_id";
    let total:i64=db.query_row(&format!("SELECT count(*){base}{where_sql}"),params![status,f.organization_id,f.manager_id,query,at],|r|r.get(0)).map_err(err)?;
    let limit=f.limit.unwrap_or(50).clamp(1,200) as i64;
    let offset=i64::try_from(f.offset).unwrap_or(i64::MAX);
    let mut stmt=db.prepare(&format!("SELECT t.id,t.title,t.note,t.organization_id,o.name,t.manager_id,m.name,t.source_message_id,t.source_case_key,t.due_at,t.remind_at,t.reminder_ack_at,t.status,t.priority,t.created_at,t.updated_at,t.completed_at{base}{where_sql}
       ORDER BY CASE WHEN t.status='open' THEN 0 ELSE 1 END, t.due_at IS NULL,t.due_at,CASE t.priority WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END,t.id DESC LIMIT ?6 OFFSET ?7")).map_err(err)?;
    let rows=stmt.query_map(params![status,f.organization_id,f.manager_id,query,at,limit,offset],|r|{
        let due:Option<i64>=r.get(9)?;let remind:Option<i64>=r.get(10)?;let ack:Option<i64>=r.get(11)?;let state:String=r.get(12)?;
        Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"note":r.get::<_,String>(2)?,"organizationId":r.get::<_,Option<i64>>(3)?,"organizationName":r.get::<_,Option<String>>(4)?,
         "managerId":r.get::<_,Option<i64>>(5)?,"managerName":r.get::<_,Option<String>>(6)?,"sourceMessageId":r.get::<_,Option<String>>(7)?,"sourceCaseKey":r.get::<_,Option<String>>(8)?,
         "dueAt":due,"remindAt":remind,"reminderAckAt":ack,"status":state,"priority":r.get::<_,String>(13)?,"createdAt":r.get::<_,i64>(14)?,"updatedAt":r.get::<_,i64>(15)?,"completedAt":r.get::<_,Option<i64>>(16)?,
         "overdue":state=="open"&&due.is_some_and(|d|d<at),"reminderDue":state=="open"&&ack.is_none()&&remind.is_some_and(|d|d<=at)}))
    }).map_err(err)?.collect::<Result<Vec<_>,_>>().map_err(err)?;
    let summary=summary(db,at)?;
    let mut org=db.prepare("SELECT id,coalesce(name,inn) FROM organizations WHERE archived_at IS NULL AND merged_into_id IS NULL AND inn<>'0000000000' ORDER BY name,id").map_err(err)?;
    let organizations=org.query_map([],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?}))).map_err(err)?.collect::<Result<Vec<_>,_>>().map_err(err)?;
    let mut managers=db.prepare("SELECT id,name FROM crm_managers WHERE active=1 ORDER BY name,id").map_err(err)?;
    let managers=managers.query_map([],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?}))).map_err(err)?.collect::<Result<Vec<_>,_>>().map_err(err)?;
    Ok(json!({"rows":rows,"total":total,"summary":summary,"organizations":organizations,"managers":managers}))
}
fn summary(db:&Connection,at:i64)->Result<Value,String>{
    db.query_row("SELECT count(CASE WHEN status='open' THEN 1 END),count(CASE WHEN status='open' AND due_at<?1 THEN 1 END),count(CASE WHEN status='open' AND reminder_ack_at IS NULL AND remind_at<=?1 THEN 1 END) FROM work_tasks",[at],|r|Ok(json!({"open":r.get::<_,i64>(0)?,"overdue":r.get::<_,i64>(1)?,"reminders":r.get::<_,i64>(2)?}))).map_err(err)
}
#[tauri::command(async)]
pub(super) fn tasks_mail_seed(local_id:i64,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let message:Option<String>=db.query_row("SELECT l.message_id FROM local_mail m JOIN mail_locations l ON l.account=m.account AND l.folder=m.folder AND l.validity=m.validity AND l.uid=m.uid WHERE m.id=?1",[local_id],|r|r.get(0)).optional().map_err(err)?;
    let Some(message)=message else{return Err("Письмо ещё не сохранено в локальном архиве. Откройте его и повторите.".into());};
    let mut stmt=db.prepare("SELECT DISTINCT o.id,o.manager_id FROM organization_messages om JOIN organizations o ON o.id=om.organization_id WHERE om.message_id=?1 AND o.archived_at IS NULL AND o.merged_into_id IS NULL AND o.inn<>'0000000000'").map_err(err)?;
    let orgs=stmt.query_map([&message],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?))).map_err(err)?.collect::<Result<Vec<_>,_>>().map_err(err)?;
    let (org,manager)=if orgs.len()==1{(Some(orgs[0].0),orgs[0].1)}else{(None,None)};
    Ok(json!({"sourceMessageId":message,"organizationId":org,"managerId":manager}))
}

#[tauri::command(async)]
pub(super) fn tasks_list(filter:Option<TaskFilter>,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;list(&db,&filter.unwrap_or_default(),now())
}
#[tauri::command(async)]
pub(super) fn tasks_save(task:TaskInput,app_handle:tauri::AppHandle)->Result<i64,String>{
    let mut db=super::open_cache(&super::cache_path(&app_handle)?)?;save(&mut db,task,now())
}
#[tauri::command(async)]
pub(super) fn tasks_action(id:i64,action:String,app_handle:tauri::AppHandle)->Result<(),String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;change_status(&db,id,&action,now())
}
#[tauri::command(async)]
pub(super) fn tasks_summary(app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;summary(&db,now())
}
#[tauri::command(async)]
pub(super) fn tasks_source(id:i64,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let message:Option<String>=db.query_row("SELECT source_message_id FROM work_tasks WHERE id=?1",[id],|r|r.get(0)).optional().map_err(err)?.flatten();
    let Some(message)=message else{return Ok(Value::Null);};
    crate::control::task_source_message(&db,&message)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn tasks_lifecycle_and_reminder_ack_are_persistent(){
        let mut db=crate::open_cache(std::path::Path::new(":memory:")).unwrap();
        let id=save(&mut db,TaskInput{title:"Ответить клиенту".into(),due_at:Some(200),remind_at:Some(150),..Default::default()},100).unwrap();
        assert_eq!(summary(&db,149).unwrap()["reminders"],0);
        assert_eq!(summary(&db,150).unwrap()["reminders"],1);
        assert_eq!(summary(&db,201).unwrap()["overdue"],1);
        change_status(&db,id,"ack",150).unwrap();
        assert_eq!(summary(&db,201).unwrap()["reminders"],0);
        change_status(&db,id,"done",202).unwrap();
        assert_eq!(summary(&db,203).unwrap()["open"],0);
        change_status(&db,id,"reopen",204).unwrap();
        assert_eq!(list(&db,&TaskFilter::default(),205).unwrap()["rows"][0]["id"],id);
        assert!(save(&mut db,TaskInput{title:"x".into(),due_at:Some(100),remind_at:Some(101),..Default::default()},1).is_err());
    }
}
