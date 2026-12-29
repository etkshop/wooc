//! Incremental, evidence-only customer memory. No automatic remote calls.
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value,json};
use std::collections::BTreeSet;

const VERSION:i64=1;
const BATCH:usize=3;
fn err(e:impl ToString)->String{e.to_string()}

// Check all verified links for each identity, not just the chosen folder.
// A disputed or reassigned message is never used in another customer's report.
const LINKS:&str="WITH linked AS (
 SELECT message_id FROM crm_verified_message_links WHERE organization_id=?1
 UNION SELECT ml.message_id FROM crm_verified_mail_links v JOIN local_mail l ON l.id=v.local_id JOIN mail_locations ml USING(account,folder,validity,uid) WHERE v.organization_id=?1
), verified AS (
 SELECT x.message_id FROM linked x
 WHERE NOT EXISTS(SELECT 1 FROM crm_verified_message_links v WHERE v.message_id=x.message_id AND v.organization_id<>?1)
 AND NOT EXISTS(SELECT 1 FROM mail_locations ml JOIN local_mail l USING(account,folder,validity,uid) JOIN crm_verified_mail_links v ON v.local_id=l.id WHERE ml.message_id=x.message_id AND v.organization_id<>?1)
)";
pub(super) fn install(db:&Connection)->Result<(),String>{
 db.execute_batch("CREATE TABLE IF NOT EXISTS customer_memory(
 organization_id INTEGER NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
 message_id TEXT NOT NULL REFERENCES mail_messages(id) ON DELETE CASCADE,
 inn TEXT NOT NULL, content_hash TEXT NOT NULL, version INTEGER NOT NULL,
 date_utc INTEGER NOT NULL, direction TEXT NOT NULL, subject TEXT NOT NULL,
 facts_json TEXT NOT NULL, PRIMARY KEY(organization_id,message_id)
 ) WITHOUT ROWID;
 CREATE INDEX IF NOT EXISTS customer_memory_by_message ON customer_memory(message_id);
 CREATE INDEX IF NOT EXISTS customer_memory_recent ON customer_memory(organization_id,date_utc DESC);").map_err(err)
}
fn inn(db:&Connection,org:i64)->Result<String,String>{
 db.query_row("SELECT inn FROM organizations WHERE id=?1 AND archived_at IS NULL AND merged_into_id IS NULL",[org],|r|r.get(0)).map_err(err)
}
const CURRENT:&str=" FROM customer_memory c JOIN verified v ON v.message_id=c.message_id JOIN mail_messages m ON m.id=c.message_id WHERE c.organization_id=?1 AND c.inn=?2 AND c.version=?3 AND c.content_hash=m.content_hash";
pub(super) fn snapshot(db:&Connection,org:i64)->Result<Value,String>{
 let identity=inn(db,org)?;
 let processed:i64=db.query_row(&format!("{LINKS} SELECT count(*){CURRENT}"),params![org,identity,VERSION],|r|r.get(0)).map_err(err)?;
 let total:i64=db.query_row(&format!("{LINKS} SELECT count(*) FROM verified"),[org],|r|r.get(0)).map_err(err)?;
 let sql=format!("{LINKS} SELECT c.message_id,c.date_utc,c.direction,c.subject,c.facts_json{CURRENT} AND c.facts_json<>'[]' ORDER BY c.date_utc DESC,c.message_id LIMIT 12");
 let mut stmt=db.prepare(&sql).map_err(err)?;
 let rows=stmt.query_map(params![org,identity,VERSION],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?))).map_err(err)?;
 let mut sources=Vec::new();
 for row in rows{
  let (message,date,direction,subject,facts)=row.map_err(err)?;
  let facts:Value=serde_json::from_str(&facts).map_err(err)?;
  let location:Option<(String,String)>=db.query_row("SELECT h.account,h.payload FROM mail_locations ml JOIN headers h USING(account,folder,validity,uid) WHERE ml.message_id=?1 ORDER BY h.date_utc DESC,h.account,h.folder,h.uid LIMIT 1",[&message],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
  let (login,header)=match location{Some((account,payload))=>(super::customer::account_login(&account),serde_json::from_str::<Value>(&payload).ok()),None=>(None,None)};
  sources.push(json!({"messageId":message,"date":if date>0{super::commercial::date_from_unix_utc(date)}else{String::new()},"direction":direction,"subject":subject,"facts":facts,"login":login,"header":header}));
 }
 Ok(json!({"processed":processed,"total":total,"sources":sources}))
}
struct Source{message:String,hash:String,date:i64,direction:String,subject:String,text:String}
fn pending(db:&Connection,org:i64,identity:&str)->Result<Vec<Source>,String>{
 let sql=format!("{LINKS} SELECT m.id,m.content_hash,h.date_utc,h.account,h.payload,substr(coalesce(json_extract(b.payload,'$.text'),''),1,6000),substr(coalesce(json_extract(b.payload,'$.html'),''),1,2000000)
 FROM verified v JOIN mail_messages m ON m.id=v.message_id JOIN mail_locations ml ON ml.message_id=m.id
 JOIN headers h ON h.account=ml.account AND h.folder=ml.folder AND h.validity=ml.validity AND h.uid=ml.uid
 JOIN bodies b ON b.account=ml.account AND b.folder=ml.folder AND b.validity=ml.validity AND b.uid=ml.uid
 WHERE m.content_hash<>'' AND (coalesce(json_extract(b.payload,'$.text'),'')<>'' OR coalesce(json_extract(b.payload,'$.html'),'')<>'')
 AND NOT EXISTS(SELECT 1 FROM customer_memory c WHERE c.organization_id=?1 AND c.message_id=m.id AND c.inn=?2 AND c.version=?3 AND c.content_hash=m.content_hash)
 ORDER BY h.date_utc DESC,m.id,h.account,h.folder,h.uid LIMIT 32");
 let mut stmt=db.prepare(&sql).map_err(err)?;
 let rows=stmt.query_map(params![org,identity,VERSION],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?))).map_err(err)?;
 let mut result=Vec::new();let mut seen=BTreeSet::new();
 for row in rows{
  let (message,hash,date,account,header,text,html)=row.map_err(err)?;
  if seen.contains(&message){continue;}
  let header:Value=serde_json::from_str(&header).map_err(err)?;
  let direction=super::customer::linked_direction(&header,&account);
  if direction=="unknown"{continue;}
  let body=super::ai::readable_mail_body(&text,&html);
  if body.trim().is_empty(){continue;}
  seen.insert(message.clone());
  result.push(Source{message,hash,date,direction:direction.into(),subject:header["subject"].as_str().unwrap_or("").chars().take(120).collect(),text:body.chars().take(1800).collect()});
  if result.len()==BATCH{break;}
 }
 Ok(result)
}
fn validate(rows:&Value,sources:&[Source])->Result<Vec<Value>,String>{
 let rows=rows["messages"].as_array().ok_or("AI не вернул результаты по письмам")?;
 if rows.len()!=sources.len(){return Err("AI пропустил часть писем; результаты не сохранены".into());}
 let mut output=vec![None;sources.len()];
 for row in rows{
  let i=row["index"].as_u64().and_then(|i|usize::try_from(i).ok()).filter(|i|*i<sources.len()).ok_or("Некорректный индекс письма")?;
  if output[i].is_some(){return Err("AI повторил индекс письма".into());}
  let facts=row["facts"].as_array().filter(|a|a.len()<=4).ok_or("Некорректный список сведений")?;
  let mut clean=Vec::new();
  for fact in facts{
   let kind=fact["kind"].as_str().filter(|k|matches!(*k,"equipment"|"requirement"|"terms"|"preference"|"commitment")).ok_or("Некорректный тип сведения")?;
   let quote=fact["quote"].as_str().filter(|q|q.trim().chars().count()>=8&&q.chars().count()<=180&&sources[i].text.contains(*q)).ok_or("AI вернул цитату, которой нет в письме; результаты не сохранены")?;
   let item=json!({"kind":kind,"quote":quote});
   if !clean.contains(&item){clean.push(item);}
  }
  output[i]=Some(json!(clean));
 }
 output.into_iter().map(|v|v.ok_or_else(||"AI пропустил письмо".to_string())).collect()
}
// Used by the transport before caching, as well as by the persistence path.
pub(super) fn valid_response(input:&str,output:&str)->bool{
 let Ok(input)=serde_json::from_str::<Value>(input)else{return false;};
 let Some(messages)=input["messages"].as_array()else{return false;};
 let Ok(output)=serde_json::from_str::<Value>(output)else{return false;};
 let sources:Vec<_>=messages.iter().map(|m|Source{message:String::new(),hash:String::new(),date:0,direction:String::new(),subject:String::new(),text:m["text"].as_str().unwrap_or("").into()}).collect();
 !sources.is_empty()&&validate(&output,&sources).is_ok()
}
pub(super) fn refresh(db:&Connection,org:i64,transport:&dyn super::ai::AiTransport,token:Option<&str>)->Result<Value,String>{
 let identity=inn(db,org)?;
 let mut sources=pending(db,org,&identity)?;
 if sources.is_empty(){let mut state=snapshot(db,org)?;state["batchProcessed"]=json!(0);return Ok(state);}
 let budget=super::ai::customer_memory_budget(db)?;
 let payload=loop{
  let value=json!({"messages":sources.iter().enumerate().map(|(i,s)|json!({"index":i,"direction":s.direction,"subject":s.subject,"text":s.text})).collect::<Vec<_>>()});
  if value.to_string().chars().count()<=budget{break value;}
  if sources.len()>1{sources.pop();}else if sources[0].text.chars().count()>250{let n=sources[0].text.chars().count()/2;sources[0].text=sources[0].text.chars().take(n).collect();}else{return Err("Лимит контекста слишком мал для анализа истории".into());}
 };
 let response=super::ai::customer_memory_extract(db,transport,token,&payload)?;
 let facts=validate(&response,&sources)?;
 let tx=rusqlite::Transaction::new_unchecked(db,rusqlite::TransactionBehavior::Immediate).map_err(err)?;
 if inn(&tx,org)?!=identity{return Err("Организация изменилась во время анализа".into());}
 for (source,facts) in sources.iter().zip(facts){
  let valid:bool=tx.query_row(&format!("{LINKS} SELECT EXISTS(SELECT 1 FROM verified v JOIN mail_messages m ON m.id=v.message_id WHERE m.id=?2 AND m.content_hash=?3)"),params![org,source.message,source.hash],|r|r.get(0)).map_err(err)?;
  if !valid{return Err("Связь письма с клиентом изменилась; результаты не сохранены".into());}
  tx.execute("INSERT INTO customer_memory(organization_id,message_id,inn,content_hash,version,date_utc,direction,subject,facts_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(organization_id,message_id) DO UPDATE SET inn=excluded.inn,content_hash=excluded.content_hash,version=excluded.version,date_utc=excluded.date_utc,direction=excluded.direction,subject=excluded.subject,facts_json=excluded.facts_json",params![org,source.message,identity,source.hash,VERSION,source.date,source.direction,source.subject,facts.to_string()]).map_err(err)?;
 }
 tx.commit().map_err(err)?;
 let mut state=snapshot(db,org)?;state["batchProcessed"]=json!(sources.len());Ok(state)
}
// Project only short evidence, never headers, identifiers, full bodies or account addresses.
pub(super) fn summary_evidence(state:&Value)->Vec<Value>{
 state["sources"].as_array().into_iter().flatten().flat_map(|s|s["facts"].as_array().into_iter().flatten().map(move |f|json!({"date":s["date"],"direction":s["direction"],"subject":s["subject"],"kind":f["kind"],"quote":f["quote"]}))).take(12).collect()
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn validates_exact_quotes_and_complete_batch(){
  let source=Source{message:"m".into(),hash:"h".into(),date:0,direction:"incoming".into(),subject:"".into(),text:"Нужен тормоз ТКГ-200, только оригинал".into()};
  let sources=[source];
  assert!(validate(&json!({"messages":[{"index":0,"facts":[{"kind":"equipment","quote":"тормоз ТКГ-200"}]}]}),&sources).is_ok());
  assert!(validate(&json!({"messages":[{"index":0,"facts":[{"kind":"equipment","quote":"тормоз ТКГ-300"}]}]}),&sources).is_err());
  assert!(validate(&json!({"messages":[]}),&sources).is_err());
  assert!(validate(&json!({"messages":[{"index":0,"facts":[]}]}),&sources).is_ok());
 }
}
