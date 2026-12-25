//! Advisory check only: exact reply source, bounded local PDF parser.
//! Never tests completeness or mutates a draft or SMTP operation.
use rusqlite::{Connection,OptionalExtension,params};
use serde::Deserialize;
use serde_json::{Value,json};
use std::collections::BTreeSet;

#[derive(Deserialize)]
pub(super) struct DraftPdf {name:String,bytes:Vec<u8>}
fn norm(s:&str)->String{s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()}
fn unit(s:&str)->String{let s=norm(s);match s.trim_end_matches('.'){"комплект"|"компл"=>"компл".into(),other=>other.to_string()}}
fn quantity(s:&str)->Option<f64>{s.trim().replace(',',".").parse::<f64>().ok().filter(|n|n.is_finite()&&*n>0.0)}
// Only a model-shaped token with letters, digits and hyphen. Do not equate
// different alphabet letters, strip suffixes, or match generic descriptions.
fn models(s:&str)->BTreeSet<String>{
    s.split(|c:char|!c.is_alphanumeric()&&c!='-').filter(|s|s.contains('-')&&s.chars().any(|c|c.is_alphabetic())&&s.chars().any(|c|c.is_ascii_digit())).map(|s|s.to_lowercase()).collect()
}
fn model_variant(a:&str,b:&str)->bool{
    a!=b&&[ (a,b),(b,a) ].iter().any(|(short,long)|long.strip_prefix(*short).is_some_and(|tail|!tail.is_empty()&&tail.chars().count()<=3&&tail.chars().all(char::is_alphabetic)))
}
fn compare(items:&[Value],invoice:&super::invoice_parser::Invoice)->Vec<String>{
    let mut warnings=Vec::new();
    for item in items{
        let name=item["name"].as_str().or_else(||item["rawDescription"].as_str()).unwrap_or("");
        if name.trim().is_empty(){continue;}
        let requested=models(name);
        let article=item["article"].as_str().unwrap_or("").trim();
        if invoice.items.len()==1&&items.len()==1&&requested.len()==1{
            let offered=models(&invoice.items[0].name);
            if offered.len()==1{
                let a=requested.iter().next().unwrap();let b=offered.iter().next().unwrap();
                if model_variant(a,b){warnings.push(format!("Исполнение: в заявке {a}, в счёте {b}. Проверьте согласованность замены."));}
            }
        }
        let matches:Vec<_>=invoice.items.iter().filter(|row|norm(&row.name)==norm(name)||(!article.is_empty()&&norm(article)==norm(&row.code)&&requested==models(&row.name)&&!requested.is_empty())).collect();
        if matches.len()!=1||items.iter().filter(|other|other["name"].as_str().is_some_and(|s|norm(s)==norm(name))).count()!=1{continue;}
        let row=matches[0];
        let Some(q)=item["quantity"].as_str().and_then(quantity)else{continue;};
        let Some(actual)=quantity(&row.quantity)else{continue;};
        let Some(u)=item["unit"].as_str()else{continue;};
        if !unit(u).is_empty()&&unit(u)==unit(&row.unit)&&(actual-q).abs()>1e-8{
            warnings.push(format!("Количество «{}»: в заявке {}, в счёте {} {}. Проверьте согласованное количество.",name,q,actual,row.unit));
        }
    }
    warnings
}
fn original_request(db:&Connection,account:&str,parent:&str)->Result<Option<(Vec<Value>,Option<String>)>,String>{
    let ids=super::thread_ids(parent);
    if ids.len()!=1{return Ok(None);}
    // Exact account and header ID. Resolve duplicates by internal message ID,
    // not subject or organization. Limit to two distinct candidates.
    let mut stmt=db.prepare("SELECT DISTINCT ml.message_id FROM headers h JOIN mail_locations ml ON ml.account=h.account AND ml.folder=h.folder AND ml.validity=h.validity AND ml.uid=h.uid WHERE h.account=?1 AND json_valid(h.payload) AND json_extract(h.payload,'$.message_id') IN (?2,?3) LIMIT 2").map_err(|e|e.to_string())?;
    let bracketed=format!("<{}>",ids[0].trim_matches(|c|c=='<'||c=='>'));
    let plain=ids[0].trim_matches(|c|c=='<'||c=='>');
    let messages=stmt.query_map(params![account,plain,bracketed],|r|r.get::<_,String>(0)).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    if messages.len()!=1{return Ok(None);}
    let message=&messages[0];
    let mut stmt=db.prepare("SELECT DISTINCT request_id FROM sales_request_sources WHERE message_id=?1 LIMIT 2").map_err(|e|e.to_string())?;
    let requests=stmt.query_map([message],|r|r.get::<_,i64>(0)).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    if requests.len()!=1{return Ok(None);}
    let (facts,_)=super::commercial::canonical_sales_live(db,Some(requests[0]))?;
    let Some(fact)=facts.iter().find(|f|f["included"]==true&&f["documentType"]=="request"&&f["direction"]=="incoming")else{return Ok(None);};
    if !fact["accountKeys"].as_array().is_some_and(|a|a.iter().any(|v|v.as_str()==Some(account))){return Ok(None);}
    let (count,inn):(i64,Option<String>)=db.query_row("SELECT count(DISTINCT o.id),min(o.inn) FROM organizations o JOIN (SELECT organization_id FROM crm_verified_message_links WHERE message_id=?1 UNION SELECT v.organization_id FROM crm_verified_mail_links v JOIN local_mail l ON l.id=v.local_id JOIN mail_locations ml ON ml.account=l.account AND ml.folder=l.folder AND ml.validity=l.validity AND ml.uid=l.uid WHERE ml.message_id=?1 AND ml.account=?2) links ON links.organization_id=o.id WHERE o.archived_at IS NULL AND o.merged_into_id IS NULL",params![message,account],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|e|e.to_string())?;
    let inn=if count==1{inn.filter(|s|super::inn::is_valid_inn(s))}else{None};
    Ok(Some((fact["items"].as_array().cloned().unwrap_or_default(),inn)))
}
#[tauri::command(async)]
pub(super) fn check_draft_invoice(account:String,in_reply_to:String,attachments:Vec<DraftPdf>,app_handle:tauri::AppHandle)->Result<Value,String>{
    if attachments.len()>3||attachments.iter().map(|a|a.bytes.len()).sum::<usize>()>4*1024*1024{return Ok(json!({"warnings":[],"checked":0,"note":"Вложения превышают лимит предварительной проверки."}));}
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let Some((items,inn))=original_request(&db,&account,&in_reply_to)?else{return Ok(json!({"warnings":[],"checked":0,"note":"Однозначная исходная заявка не найдена."}));};
    let mut warnings=Vec::new();let mut checked=0;
    for attachment in attachments{
        if !attachment.name.to_lowercase().ends_with(".pdf"){continue;}
        let Ok(Some(invoice))=super::document_extraction::draft_invoice(&attachment.bytes)else{continue;};
        checked+=1;
        if let Some(expected)=&inn{if expected!=&invoice.buyer{warnings.push(format!("{}: ИНН покупателя в счёте {} отличается от ИНН организации заявки {}. Проверьте реквизиты.",attachment.name,invoice.buyer,expected));}}
        warnings.extend(compare(&items,&invoice).into_iter().map(|w|format!("{}: {w}",attachment.name)));
    }
    warnings.truncate(12);
    Ok(json!({"warnings":warnings,"checked":checked,"note":if checked==0{"Не удалось распознать поддерживаемый счёт 1С."}else{"Проверены только однозначные совпадения. Это не проверка полноты ответа."}}))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn suffix_and_unit_are_not_silently_removed(){
        assert!(model_variant("ккт-61","ккт-61а"));
        assert!(!model_variant("ккт-61","ккт-62"));
        assert_ne!(models("ККТ-61"),models("ККТ-61А"));
        assert_eq!(unit("шт."),unit("шт"));
        assert_ne!(unit("шт"),unit("комплект"));
    }
}
