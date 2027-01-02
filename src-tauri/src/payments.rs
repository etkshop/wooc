//! Local, explicit XLSX import of bank-posted customer receipts from 1C.
//! Bank movements are not sales; uncertain allocations never mark invoices paid.
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value,json};
use std::collections::BTreeMap;

const MAX_BYTES:usize=4*1024*1024;
const MAX_ROWS:usize=20_000;

pub(super) fn install(db:&Connection)->Result<(),String>{
    db.execute_batch("CREATE TABLE IF NOT EXISTS payment_import_batches(
        id INTEGER PRIMARY KEY,
        supplier_inn TEXT NOT NULL,
        file_hash TEXT NOT NULL,
        imported_at INTEGER NOT NULL DEFAULT (unixepoch()),
        row_count INTEGER NOT NULL,
        inserted_count INTEGER NOT NULL,
        UNIQUE(supplier_inn,file_hash)
    );
    CREATE TABLE IF NOT EXISTS customer_payments(
        id INTEGER PRIMARY KEY,
        batch_id INTEGER NOT NULL REFERENCES payment_import_batches(id),
        supplier_inn TEXT NOT NULL,
        document_number TEXT NOT NULL,
        bank_year TEXT NOT NULL,
        bank_number TEXT NOT NULL,
        bank_date TEXT NOT NULL,
        posted_date TEXT NOT NULL,
        amount_minor INTEGER NOT NULL CHECK(amount_minor>0),
        currency TEXT NOT NULL,
        payer TEXT NOT NULL,
        payer_inn TEXT,
        purpose TEXT NOT NULL,
        invoice_number TEXT,
        invoice_date TEXT,
        fingerprint TEXT NOT NULL,
        UNIQUE(supplier_inn,bank_year,document_number)
    );
    CREATE INDEX IF NOT EXISTS customer_payment_invoice ON customer_payments(supplier_inn,invoice_number,currency);
    CREATE INDEX IF NOT EXISTS customer_payment_bank ON customer_payments(supplier_inn,bank_date,bank_number,currency);
    ").map_err(err)
}
pub(super) fn install_manual_links(db:&Connection)->Result<(),String>{
    db.execute_batch("CREATE TABLE IF NOT EXISTS payment_manual_links(
        payment_id INTEGER PRIMARY KEY REFERENCES customer_payments(id),
        invoice_reference TEXT NOT NULL,
        buyer_inn TEXT NOT NULL,
        invoice_date TEXT NOT NULL,
        reason TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS payment_manual_invoice ON payment_manual_links(invoice_reference);
    CREATE TABLE IF NOT EXISTS payment_link_history(
        id INTEGER PRIMARY KEY,
        payment_id INTEGER NOT NULL REFERENCES customer_payments(id),
        invoice_reference TEXT NOT NULL,
        action TEXT NOT NULL CHECK(action IN ('link','unlink')),
        reason TEXT NOT NULL,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    );
    CREATE INDEX IF NOT EXISTS payment_link_history_payment ON payment_link_history(payment_id,id);
    ").map_err(err)
}
pub(super) fn install_corrections(db:&Connection)->Result<(),String>{
    db.execute_batch("CREATE TABLE IF NOT EXISTS payment_correction_history(
        id INTEGER PRIMARY KEY,
        payment_id INTEGER NOT NULL REFERENCES customer_payments(id),
        old_fingerprint TEXT NOT NULL,
        new_fingerprint TEXT NOT NULL,
        old_payload TEXT NOT NULL,
        new_payload TEXT NOT NULL,
        report_hash TEXT NOT NULL,
        reason TEXT NOT NULL,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    );
    CREATE INDEX IF NOT EXISTS payment_correction_payment ON payment_correction_history(payment_id,id);
    ").map_err(err)
}
fn err(e:impl ToString)->String{e.to_string()}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
struct Payment {
    document_number:String,bank_number:String,bank_date:String,posted_date:String,
    amount_minor:i64,currency:String,payer:String,payer_inn:Option<String>,
    purpose:String,invoice_number:Option<String>,invoice_date:Option<String>,
}
impl Payment {
    fn year(&self)->&str{&self.bank_date[..4]}
    fn fingerprint(&self)->Result<String,String>{
        Ok(super::ocr::sha256_hex(&serde_json::to_vec(self).map_err(err)?))
    }
}
#[derive(Default)]
struct Parsed {
    rows:usize,
    ignored:BTreeMap<String,usize>,
    payments:Vec<Payment>,
}
fn normalize(s:&str)->String{
    s.to_lowercase().replace('ё',"е").split_whitespace().collect::<Vec<_>>().join(" ")
}
fn normalized_payer(s:&str)->String{
    let n=normalize(s);
    let mut tokens:Vec<_>=n.split(|c:char|!c.is_alphanumeric()).filter(|s|!s.is_empty()).collect();
    tokens.sort_unstable();
    tokens.join(" ")
}
fn iso_date(y:u32,m:u32,d:u32)->Option<String>{
    if !(1900..=9999).contains(&y)||!(1..=12).contains(&m){return None;}
    let max=match m{2 if y%4==0&&(y%100!=0||y%400==0)=>29,2=>28,4|6|9|11=>30,_=>31};
    if d==0||d>max{return None;}
    Some(format!("{y:04}-{m:02}-{d:02}"))
}
fn date(s:&str)->Option<String>{
    let s=s.trim();
    let a:Vec<_>=s.split('.').collect();
    if a.len()==3{
        let mut y:u32=a[2].parse().ok()?;
        if a[2].len()==2{y+=2000;}
        return iso_date(y,a[1].parse().ok()?,a[0].parse().ok()?);
    }
    let a:Vec<_>=s.split('-').collect();
    if a.len()==3&&a[0].len()==4{return iso_date(a[0].parse().ok()?,a[1].parse().ok()?,a[2].parse().ok()?);}
    None
}
fn amount(s:&str)->Option<i64>{
    let cleaned:String=s.chars().filter(|c|!c.is_whitespace()).collect();
    let normalized=cleaned.replace(',',".");
    let (a,b)=normalized.split_once('.').unwrap_or((&normalized,""));
    if a.is_empty()||!a.chars().all(|c|c.is_ascii_digit())||b.len()>2||!b.chars().all(|c|c.is_ascii_digit()){return None;}
    let whole=a.parse::<i64>().ok()?;
    let cents=if b.is_empty(){0}else if b.len()==1{b.parse::<i64>().ok()?*10}else{b.parse::<i64>().ok()?};
    whole.checked_mul(100)?.checked_add(cents)
}
// Accept the ETK invoice namespace only. Multiple distinct numbers are
// intentionally left unallocated: never distribute by amount or proximity.
fn invoice_hint(purpose:&str)->(Option<String>,Option<String>){
    let text=normalize(purpose).replace(['–','—','−'],"-");
    let mut hits=Vec::new();
    for (offset,_) in text.match_indices("ут"){
        if text[..offset].chars().next_back().is_some_and(|c|c.is_alphanumeric()&&c!='n'){continue;}
        let tail=text[offset+"ут".len()..].trim_start();
        let Some(tail)=tail.strip_prefix('-')else{continue;};
        let tail=tail.trim_start();
        let n=tail.bytes().take_while(|b|b.is_ascii_digit()).count();
        if n==0||n>12||tail[n..].chars().next().is_some_and(char::is_alphanumeric){continue;}
        hits.push((format!("УТ-{}",&tail[..n]),&tail[n..]));
    }
    if hits.len()!=1{return(None,None);}
    let (number,tail)=hits.pop().unwrap();
    let invoice_date=(||{
        let tail=tail.trim_start_matches(|c:char|c.is_whitespace()||c=='.').strip_prefix("от")?.trim_start();
        let n=tail.bytes().take_while(|b|b.is_ascii_digit()||*b==b'.').count();
        if n==0{return None;}
        if let Some(value)=date(tail[..n].trim_end_matches('.')){return Some(value);}
        let mut words=tail.split_whitespace();
        let day:u32=words.next()?.parse().ok()?;
        let month=words.next()?;
        let year=words.next()?.trim_end_matches('.');
        if year.len()!=4{return None;}
        let m=["января","февраля","марта","апреля","мая","июня","июля","августа","сентября","октября","ноября","декабря"].iter().position(|m|*m==month)?+1;
        iso_date(year.parse().ok()?,m as u32,day)
    })();
    (Some(number),invoice_date)
}
fn non_customer(purpose:&str)->bool{
    let n=normalize(purpose);
    ["депозит","выплата процент","начисленных процент","начисл(накопл)","возврат средств","возврат денежных средств","возврат средств с д/с","пополнение оборотных","покупку валют","конверсионн","перевод собственных","внутренний перевод","комиссия банка","возврат займа","возврат аванса"].iter().any(|s|n.contains(*s))
}

fn parse_sheet(rows:&[BTreeMap<u32,String>])->Result<Parsed,String>{
    let required=["номер","проведено банком","поступление","списание","валюта","назначение платежа","контрагент","операция","номер по банку","дата по банку"];
    let mut header=None;
    for (index,row) in rows.iter().enumerate().take(30){
        let map:BTreeMap<String,u32>=row.iter().map(|(c,v)|(normalize(v),*c)).collect();
        if required.iter().all(|n|map.contains_key(*n)){
            if header.is_some(){return Err("Несколько заголовков отчёта".into());}
            header=Some((index,map));
            break;
        }
    }
    let Some((start,columns))=header else{return Err("Не найден заголовок отчёта 1С о движении денежных средств".into());};
    let mut result=Parsed::default();
    for row in rows.iter().skip(start+1){
        let get=|name:&str|columns.get(name).and_then(|col|row.get(col)).map(|s|s.trim()).unwrap_or("");
        if row.values().all(|v|v.trim().is_empty()){continue;}
        result.rows+=1;
        if result.rows>MAX_ROWS{return Err("Слишком много строк: разделите отчёт по периодам".into());}
        let op=normalize(get("операция"));
        let purpose=get("назначение платежа");
        let reason=if op!="поступление оплаты от клиента"{Some("other_operation")}
        else if !get("есть ошибки проверки контрагентов").is_empty()&&normalize(get("есть ошибки проверки контрагентов"))!="нет"{Some("counterparty_error")}
        else if non_customer(purpose){Some("non_customer")}
        else if get("проведено банком").is_empty(){Some("not_posted")}
        else{None};
        if let Some(reason)=reason{*result.ignored.entry(reason.into()).or_default()+=1;continue;}
        let Some(posted_date)=date(get("проведено банком")) else{*result.ignored.entry("invalid_date".into()).or_default()+=1;continue;};
        let Some(bank_date)=date(get("дата по банку")) else{*result.ignored.entry("invalid_date".into()).or_default()+=1;continue;};
        if posted_date<bank_date{*result.ignored.entry("invalid_date".into()).or_default()+=1;continue;}
        let Some(amount_minor)=amount(get("поступление")).filter(|v|*v>0) else{*result.ignored.entry("invalid_amount".into()).or_default()+=1;continue;};
        if !get("списание").is_empty()&&amount(get("списание"))!=Some(0){*result.ignored.entry("invalid_amount".into()).or_default()+=1;continue;}
        let currency=get("валюта").to_ascii_uppercase();
        // RUB and currencies with two minor digits only; do not assume JPY etc.
        if !matches!(currency.as_str(),"RUB"|"USD"|"EUR"|"CNY"){*result.ignored.entry("unsupported_currency".into()).or_default()+=1;continue;}
        let (doc,bank,payer)=(get("номер"),get("номер по банку"),get("контрагент"));
        if doc.is_empty()||bank.is_empty()||payer.is_empty()||purpose.is_empty()||doc.len()>128||bank.len()>128||payer.len()>1024||purpose.len()>8192{
            *result.ignored.entry("missing_fields".into()).or_default()+=1;continue;
        }
        let inn=get("инн контрагента");
        let payer_inn=if inn.is_empty(){None}else if matches!(inn.len(),10|12)&&inn.chars().all(|c|c.is_ascii_digit()){Some(inn.into())}else{
            *result.ignored.entry("counterparty_error".into()).or_default()+=1;continue;
        };
        let (invoice_number,invoice_date)=invoice_hint(purpose);
        result.payments.push(Payment{document_number:doc.into(),bank_number:bank.into(),bank_date,posted_date,amount_minor,currency,payer:payer.into(),payer_inn,purpose:purpose.into(),invoice_number,invoice_date});
    }
    Ok(result)
}
fn parse_xlsx(bytes:Vec<u8>)->Result<Parsed,String>{
    if bytes.is_empty()||bytes.len()>MAX_BYTES{return Err("Выберите XLSX не более 4 МиБ".into());}
    let sheets=super::document_extraction::extract("payments.xlsx",bytes)?;
    let mut parsed=None;
    for (_name,cells) in sheets{
        let mut rows:BTreeMap<u32,BTreeMap<u32,String>>=BTreeMap::new();
        // Formula cells are not a bank export. Reject rather than trusting
        // cached formula values or executing formula content.
        for (r,c,raw,_typed,formula) in cells{
            if formula.is_some(){return Err("Отчёт содержит формулы. Выгрузите исходный XLSX из 1С без формул.".into());}
            rows.entry(r).or_default().insert(c,raw);
        }
        let rows:Vec<_>=rows.into_values().collect();
        match parse_sheet(&rows){
            Ok(value)=>{if parsed.is_some(){return Err("Несколько листов с платежами: выгрузите один отчёт".into());}parsed=Some(value);}
            Err(e) if e=="Не найден заголовок отчёта 1С о движении денежных средств"=>{},
            Err(e)=>return Err(e),
        }
    }
    parsed.ok_or_else(||"Не найден лист отчёта 1С".into())
}

fn own_suppliers(db:&Connection)->Result<Vec<Value>,String>{
    let mut stmt=db.prepare("SELECT o.inn,o.name FROM own_organizations x JOIN organizations o ON o.id=x.organization_id ORDER BY o.name,o.inn").map_err(err)?;
    let rows=stmt.query_map([],|r|Ok(json!({"inn":r.get::<_,String>(0)?,"name":r.get::<_,Option<String>>(1)?}))).map_err(err)?;
    rows.collect::<Result<Vec<_>,_>>().map_err(err)
}
fn verify_supplier(db:&Connection,inn:&str)->Result<(),String>{
    if !own_suppliers(db)?.iter().any(|s|s["inn"].as_str()==Some(inn)){return Err("Выберите собственную организацию — получателя платежей".into());}
    Ok(())
}
fn matches_invoice<'a>(p:&Payment,supplier:&str,facts:impl IntoIterator<Item=&'a Value>)->Option<String>{
    let number=p.invoice_number.as_deref()?;
    // Require explicit date; no guessing a year from an incomplete purpose.
    let date=p.invoice_date.as_deref()?;
    let payer=normalized_payer(&p.payer);
    if payer.is_empty(){return None;}
    let mut matches=facts.into_iter().filter(|f| f["supplier"]["inn"].as_str()==Some(supplier)
        && f["number"].as_str().is_some_and(|s|normalize(s)==normalize(number))
        && f["invoiceDate"].as_str()==Some(date)
        && f["currency"].as_str()==Some(p.currency.as_str())
        && date<=p.bank_date.as_str()
        && if let Some(inn)=&p.payer_inn {f["buyer"]["inn"].as_str()==Some(inn.as_str())}
        else {f["buyer"]["name"].as_str().is_some_and(|s|normalized_payer(s)==payer)});
    let f=matches.next()?;
    if matches.next().is_some()||f["included"]!=true||f["direction"]!="outgoing_confirmed"
        ||f["documentType"]=="invoice_factura_upd"
        ||f["totalMinor"].as_i64().unwrap_or(0)<=0{return None;}
    f["reference"].as_str().map(str::to_string)
}
#[derive(Clone)]
struct ManualLink{reference:String,buyer_inn:String,invoice_date:String}
fn manual_links(db:&Connection)->Result<BTreeMap<i64,ManualLink>,String>{
    let mut stmt=db.prepare("SELECT payment_id,invoice_reference,buyer_inn,invoice_date FROM payment_manual_links").map_err(err)?;
    let rows=stmt.query_map([],|r|Ok((r.get(0)?,ManualLink{reference:r.get(1)?,buyer_inn:r.get(2)?,invoice_date:r.get(3)?}))).map_err(err)?;
    rows.collect::<Result<BTreeMap<_,_>,_>>().map_err(err)
}
fn manual_eligible(p:&Payment,supplier:&str,f:&Value)->bool{
    f["included"]==true && f["direction"]=="outgoing_confirmed"
        && f["documentType"]!="invoice_factura_upd"
        && f["totalMinor"].as_i64().unwrap_or(0)>0
        && f["supplier"]["inn"].as_str()==Some(supplier)
        && f["currency"].as_str()==Some(p.currency.as_str())
        && f["invoiceDate"].as_str().is_some_and(|d|d<=p.bank_date.as_str())
        && f["buyer"]["inn"].as_str().is_some_and(|inn|!inn.is_empty() && p.payer_inn.as_deref().map_or_else(
            ||f["buyer"]["name"].as_str().is_some_and(|name|normalized_payer(name)==normalized_payer(&p.payer)),|known|known==inn))
}
fn manual_reference(p:&Payment,supplier:&str,link:&ManualLink,facts:&[&Value])->Option<String>{
    let mut candidates=facts.iter().copied().filter(|f|f["reference"].as_str()==Some(link.reference.as_str()));
    let fact=candidates.next()?;
    if candidates.next().is_some()||!manual_eligible(p,supplier,fact)
        ||fact["buyer"]["inn"].as_str()!=Some(link.buyer_inn.as_str())
        ||fact["invoiceDate"].as_str()!=Some(link.invoice_date.as_str()){return None;}
    Some(link.reference.clone())
}
fn payment_row(r:&rusqlite::Row<'_>,offset:usize)->rusqlite::Result<Payment>{
    Ok(Payment{document_number:r.get(offset)?,bank_number:r.get(offset+1)?,bank_date:r.get(offset+2)?,posted_date:r.get(offset+3)?,amount_minor:r.get(offset+4)?,currency:r.get(offset+5)?,payer:r.get(offset+6)?,payer_inn:r.get(offset+7)?,purpose:r.get(offset+8)?,invoice_number:r.get(offset+9)?,invoice_date:r.get(offset+10)?})
}
fn is_own_payer(p:&Payment,suppliers:&[Value])->bool{
    suppliers.iter().any(|s| p.payer_inn.as_deref().is_some_and(|inn|s["inn"].as_str()==Some(inn))
        || s["name"].as_str().is_some_and(|name|normalized_payer(name)==normalized_payer(&p.payer)))
}
// Only a unique, unchanged bank identity can be corrected automatically after
// explicit review. Renumbering, payer/currency changes and year changes remain blocked.
fn correction_allowed(old:&Payment,new:&Payment)->bool{
    old.document_number==new.document_number && old.bank_number==new.bank_number
        && old.bank_date==new.bank_date && old.currency==new.currency
        && normalized_payer(&old.payer)==normalized_payer(&new.payer)
        && old.payer_inn==new.payer_inn
}
fn correction_target(db:&Connection,supplier:&str,p:&Payment)->Result<Option<(i64,String,Payment)>,String>{
    db.query_row("SELECT id,fingerprint,document_number,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date FROM customer_payments WHERE supplier_inn=?1 AND bank_year=?2 AND document_number=?3",params![supplier,p.year(),p.document_number],|r|Ok((r.get(0)?,r.get(1)?,payment_row(r,2)?))).optional().map_err(err)
}
fn correction_blocked(db:&Connection,id:i64,new:&Payment,supplier:&str,fp:&str)->Result<bool,String>{
    // An old overlapping export must never silently undo a prior correction.
    let historical:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM payment_correction_history WHERE payment_id=?1 AND old_fingerprint=?2)",params![id,fp],|r|r.get(0)).map_err(err)?;
    if historical{return Ok(true);}
    let mut stmt=db.prepare("SELECT id,payer,payer_inn FROM customer_payments WHERE supplier_inn=?1 AND bank_date=?2 AND bank_number=?3 AND currency=?4 AND id<>?5").map_err(err)?;
    let rows=stmt.query_map(params![supplier,new.bank_date,new.bank_number,new.currency,id],|r|Ok((r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?))).map_err(err)?;
    for row in rows{let (payer,inn)=row.map_err(err)?;if normalized_payer(&payer)==normalized_payer(&new.payer)||(new.payer_inn.is_some()&&inn==new.payer_inn){return Ok(true);}}
    Ok(false)
}
fn correct_payment(db:&mut Connection,bytes:Vec<u8>,supplier:&str,report_hash:&str,id:i64,expected_old:&str,expected_new:&str,reason:&str)->Result<(),String>{
    let reason=reason.trim();
    if reason.is_empty()||reason.len()>2048{return Err("Укажите основание исправления (до 2048 байт)".into());}
    if bytes.is_empty()||bytes.len()>MAX_BYTES||super::ocr::sha256_hex(&bytes)!=report_hash{return Err("Файл изменился. Выполните предварительную проверку заново.".into());}
    let parsed=parse_xlsx(bytes)?;
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    verify_supplier(&tx,supplier)?;
    let (actual_supplier,old)=load_payment(&tx,id)?;
    if actual_supplier!=supplier{return Err("Не совпадает получатель".into());}
    let actual:String=tx.query_row("SELECT fingerprint FROM customer_payments WHERE id=?1",params![id],|r|r.get(0)).map_err(err)?;
    if actual!=expected_old{return Err("Платёж изменился. Обновите предварительную проверку.".into());}
    let mut matches=parsed.payments.iter().filter(|p|p.document_number==old.document_number&&p.year()==old.year());
    let new=matches.next().ok_or("Платёж не найден в отчёте")?;
    if matches.next().is_some(){return Err("В отчёте несколько записей с одним номером".into());}
    if parsed.payments.iter().any(|other|other.document_number!=new.document_number
        &&other.bank_date==new.bank_date&&other.bank_number==new.bank_number&&other.currency==new.currency
        &&(normalized_payer(&other.payer)==normalized_payer(&new.payer)||(new.payer_inn.is_some()&&other.payer_inn==new.payer_inn))){
        return Err("В отчёте конфликтующие банковские операции. Запись не изменена.".into());
    }
    let new_fp=new.fingerprint()?;
    if new_fp!=expected_new||new_fp==actual||!correction_allowed(&old,new)||is_own_payer(new,&own_suppliers(&tx)?)||correction_blocked(&tx,id,new,supplier,&new_fp)?{
        return Err("Неоднозначное исправление или устаревшая выгрузка. Запись не изменена.".into());
    }
    // Preserve the receipt id and original batch. A changed purpose or invoice
    // hint invalidates a manual decision; amount/posting-only edits preserve it.
    if old.purpose!=new.purpose||old.invoice_number!=new.invoice_number||old.invoice_date!=new.invoice_date{
        let link:Option<String>=tx.query_row("SELECT invoice_reference FROM payment_manual_links WHERE payment_id=?1",params![id],|r|r.get(0)).optional().map_err(err)?;
        if let Some(reference)=link{
            tx.execute("DELETE FROM payment_manual_links WHERE payment_id=?1",params![id]).map_err(err)?;
            tx.execute("INSERT INTO payment_link_history(payment_id,invoice_reference,action,reason) VALUES(?1,?2,'unlink',?3)",params![id,reference,format!("Исправление назначения платежа: {reason}")]).map_err(err)?;
        }
    }
    tx.execute("INSERT INTO payment_correction_history(payment_id,old_fingerprint,new_fingerprint,old_payload,new_payload,report_hash,reason) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,actual,new_fp,serde_json::to_string(&old).map_err(err)?,serde_json::to_string(new).map_err(err)?,report_hash,reason]).map_err(err)?;
    tx.execute("UPDATE customer_payments SET posted_date=?1,amount_minor=?2,payer=?3,purpose=?4,invoice_number=?5,invoice_date=?6,fingerprint=?7 WHERE id=?8",params![new.posted_date,new.amount_minor,new.payer,new.purpose,new.invoice_number,new.invoice_date,new_fp,id]).map_err(err)?;
    tx.commit().map_err(err)
}
fn import_report(db:&mut Connection,bytes:Vec<u8>,supplier:&str,commit:bool,expected_hash:Option<&str>)->Result<Value,String>{
    if bytes.is_empty()||bytes.len()>MAX_BYTES{return Err("Выберите XLSX не более 4 МиБ".into());}
    let hash=super::ocr::sha256_hex(&bytes);
    if commit&&expected_hash!=Some(hash.as_str()){return Err("Файл изменился после проверки. Проверьте его заново.".into());}
    let parsed=parse_xlsx(bytes)?;
    // No DB writes on preview. Commit reparses the same bytes and
    // rechecks all keys within a single writer transaction.
    // A competing writer can invalidate a deferred read snapshot; SQLite
    // then aborts the upgrade. The user can retry safely, without holding
    // the mail-cache writer lock throughout invoice matching.
    let tx=db.transaction_with_behavior(TransactionBehavior::Deferred).map_err(err)?;
    verify_supplier(&tx,supplier)?;
    let suppliers=own_suppliers(&tx)?;
    let (facts,_)=super::commercial::canonical_invoices(&tx)?;
    let mut by_number:BTreeMap<String,Vec<&Value>>=BTreeMap::new();
    for fact in &facts {
        if fact["supplier"]["inn"].as_str()==Some(supplier) {
            if let Some(number)=fact["number"].as_str(){by_number.entry(normalize(number)).or_default().push(fact);}
        }
    }
    let mut ignored=parsed.ignored;
    let mut duplicates=0usize;
    let mut conflicts=0usize;
    let mut matched=0usize;
    let mut totals:BTreeMap<String,i64>=BTreeMap::new();
    let mut pending=Vec::new();
    let mut seen:BTreeMap<(String,String),String>=BTreeMap::new();
    let mut bank_seen:BTreeMap<(String,String,String,String),String>=BTreeMap::new();
    let mut preview=Vec::new();
    let mut corrections=Vec::new();
    let mut key_counts:BTreeMap<(String,String),usize>=BTreeMap::new();
    for p in &parsed.payments{*key_counts.entry((p.year().to_string(),p.document_number.clone())).or_default()+=1;}
    for p in parsed.payments{
        if is_own_payer(&p,&suppliers){*ignored.entry("own_transfer".into()).or_default()+=1;continue;}
        let fp=p.fingerprint()?;
        let key=(p.year().to_string(),p.document_number.clone());
        let existing:Option<String>=tx.query_row("SELECT fingerprint FROM customer_payments WHERE supplier_inn=?1 AND bank_year=?2 AND document_number=?3",params![supplier,key.0,key.1],|r|r.get(0)).optional().map_err(err)?;
        let prior=seen.get(&key).or(existing.as_ref());
        if let Some(prior)=prior{
            if prior==&fp{duplicates+=1;}else{
                conflicts+=1;
                if corrections.len()<100 && key_counts.get(&key)==Some(&1){
                    if let Some((id,old_fp,old))=correction_target(&tx,supplier,&p)?{
                        if correction_allowed(&old,&p)&&!correction_blocked(&tx,id,&p,supplier,&fp)?{
                            corrections.push(json!({"id":id,"oldFingerprint":old_fp,"newFingerprint":fp,"old":old,"new":p}));
                        }
                    }
                }
                if preview.len()<100{preview.push(json!({"payment":p,"state":"conflict"}));}
            }
            continue;
        }
        // The export has no bank account or stable GUID. Detect suspicious
        // repeated bank document identities with changed 1C numbers too.
        // Never silently merge two possible receipts.
        let bank_key=(p.bank_date.clone(),p.bank_number.clone(),p.currency.clone(),normalized_payer(&p.payer));
        let local_conflict=bank_seen.get(&bank_key).is_some_and(|doc|doc!=&p.document_number);
        let db_conflict={
            let mut stmt=tx.prepare("SELECT document_number,payer,payer_inn FROM customer_payments WHERE supplier_inn=?1 AND bank_date=?2 AND bank_number=?3 AND currency=?4").map_err(err)?;
            let rows=stmt.query_map(params![supplier,p.bank_date,p.bank_number,p.currency],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?))).map_err(err)?;
            let mut conflict=false;
            for row in rows{
                let (doc,payer,inn)=row.map_err(err)?;
                if doc!=p.document_number&&(normalized_payer(&payer)==bank_key.3||(p.payer_inn.is_some()&&inn==p.payer_inn)){conflict=true;break;}
            }
            conflict
        };
        if local_conflict||db_conflict{conflicts+=1;if preview.len()<100{preview.push(json!({"payment":p,"state":"conflict"}));}continue;}
        bank_seen.insert(bank_key,p.document_number.clone());
        seen.insert(key,fp.clone());
        let reference=p.invoice_number.as_deref().and_then(|number|by_number.get(&normalize(number))).and_then(|facts|matches_invoice(&p,supplier,facts.iter().copied()));
        if reference.is_some(){matched+=1;}
        let total=totals.entry(p.currency.clone()).or_default();
        *total=total.checked_add(p.amount_minor).ok_or("Слишком большая сумма")?;
        if preview.len()<100{preview.push(json!({"payment":p,"state":if reference.is_some(){"matched"}else{"unallocated"},"invoiceReference":reference}));}
        pending.push((p,fp));
    }
    let new_count=pending.len();
    let mut inserted=0usize;
    if commit&&conflicts>0{return Err("Найдены изменённые или конфликтующие номера документов 1С. Импорт отменён; ранее сохранённые платежи не изменены.".into());}
    if commit&&!pending.is_empty(){
        tx.execute("INSERT INTO payment_import_batches(supplier_inn,file_hash,row_count,inserted_count) VALUES(?1,?2,?3,?4)",params![supplier,hash,parsed.rows as i64,new_count as i64]).map_err(err)?;
        let batch=tx.last_insert_rowid();
        for (p,fp) in pending{
            tx.execute("INSERT INTO customer_payments(batch_id,supplier_inn,document_number,bank_year,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date,fingerprint) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",params![batch,supplier,p.document_number,p.year(),p.bank_number,p.bank_date,p.posted_date,p.amount_minor,p.currency,p.payer,p.payer_inn,p.purpose,p.invoice_number,p.invoice_date,fp]).map_err(err)?;
            inserted+=1;
        }
    }
    tx.commit().map_err(err)?;
    Ok(json!({"rows":parsed.rows,"ignored":ignored,"newCount":new_count,"duplicates":duplicates,"conflicts":conflicts,"matched":matched,"unallocated":new_count-matched,"totalsByCurrency":totals,"preview":preview,"inserted":inserted,"committed":commit,"reportHash":hash,"corrections":corrections}))
}

// Re-evaluate allocation against the current canonical facts: a new invoice
// or a newly discovered ambiguity may change a previously unallocated payment.
// No stored "paid" flag and no modification of invoice or control data.
pub(super) fn invoice_payment_status(db:&Connection,group:&Value,facts:&[Value])->Result<Value,String>{
    let candidates:Vec<&Value>=facts.iter().collect();
    invoice_payment_status_candidates(db,group,&candidates)
}
fn invoice_payment_status_candidates(db:&Connection,group:&Value,facts:&[&Value])->Result<Value,String>{
    let unknown=||json!({"state":"unknown","receivedMinor":0,"payments":[]});
    let (Some(supplier),Some(number),Some(reference),Some(currency),Some(total))=(group["supplier"]["inn"].as_str(),group["number"].as_str(),group["reference"].as_str(),group["currency"].as_str(),group["totalMinor"].as_i64())else{return Ok(unknown());};
    if group["included"]!=true||group["direction"]!="outgoing_confirmed"
        ||group["documentType"]=="invoice_factura_upd"||total<=0{return Ok(unknown());}
    // Normalize invoice number in the same restricted namespace as import.
    let number=invoice_hint(number).0;
    let mut stmt=db.prepare("SELECT p.id,p.document_number,p.bank_number,p.bank_date,p.posted_date,p.amount_minor,p.currency,p.payer,p.payer_inn,p.purpose,p.invoice_number,p.invoice_date,m.invoice_reference,m.buyer_inn,m.invoice_date FROM customer_payments p LEFT JOIN payment_manual_links m ON m.payment_id=p.id WHERE p.supplier_inn=?1 AND p.currency=?3 AND (m.invoice_reference=?4 OR (m.payment_id IS NULL AND p.invoice_number=?2)) ORDER BY p.posted_date,p.id").map_err(err)?;
    let rows=stmt.query_map(params![supplier,number,currency,reference],|r|{
        let link:Option<String>=r.get(12)?;
        let manual=match link{Some(reference)=>Some(ManualLink{reference,buyer_inn:r.get(13)?,invoice_date:r.get(14)?}),None=>None};
        Ok((payment_row(r,1)?,manual))
    }).map_err(err)?;
    let suppliers=own_suppliers(db)?;
    let mut received=0i64;let mut evidence=Vec::new();
    for row in rows{
        let (p,manual)=row.map_err(err)?;
        if is_own_payer(&p,&suppliers){continue;}
        let linked=match &manual{
            Some(link)=>manual_reference(&p,supplier,link,facts),
            None=>matches_invoice(&p,supplier,facts.iter().copied())
        };
        if linked.as_deref()!=Some(reference){continue;}
        received=received.checked_add(p.amount_minor).ok_or("Слишком большая сумма")?;
        evidence.push(json!({"documentNumber":p.document_number,"bankNumber":p.bank_number,"date":p.posted_date,"amountMinor":p.amount_minor,"manual":manual.is_some()}));
    }
    let state=if received==0{"unknown"}else if received<total{"partial"}else if received==total{"paid"}else{"overpaid"};
    Ok(json!({"state":state,"receivedMinor":received,"totalMinor":total,"currency":currency,"payments":evidence}))
}

/// Resolve each imported receipt against the full canonical invoice universe,
/// then apply the visible scope. Period refers to bank posting, not invoice issue.
fn visit_linked_receipts(db:&Connection,facts:&[&Value],visible:&std::collections::BTreeSet<&str>,from:Option<&str>,to:Option<&str>,mut visit:impl FnMut(&Value,&Payment,bool)->Result<(),String>)->Result<(),String>{
    if visible.is_empty(){return Ok(());}
    let mut groups:BTreeMap<String,Vec<&Value>>=BTreeMap::new();
    let mut by_ref:BTreeMap<&str,&Value>=BTreeMap::new();
    for &fact in facts{
        if let Some(number)=fact["number"].as_str(){groups.entry(normalize(number)).or_default().push(fact);}
        if let Some(reference)=fact["reference"].as_str(){
            // A repeated canonical reference cannot be safely allocated.
            by_ref.entry(reference).and_modify(|v|*v=&Value::Null).or_insert(fact);
        }
    }
    let suppliers=own_suppliers(db)?;
    let links=manual_links(db)?;
    let sql=match (from,to){
        (Some(_),Some(_))=>"SELECT id,supplier_inn,document_number,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date FROM customer_payments WHERE posted_date>=?1 AND posted_date<=?2 ORDER BY posted_date DESC,id DESC",
        (Some(_),None)=>"SELECT id,supplier_inn,document_number,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date FROM customer_payments WHERE posted_date>=?1 AND ?2 IS NULL ORDER BY posted_date DESC,id DESC",
        (None,Some(_))=>"SELECT id,supplier_inn,document_number,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date FROM customer_payments WHERE ?1 IS NULL AND posted_date<=?2 ORDER BY posted_date DESC,id DESC",
        (None,None)=>"SELECT id,supplier_inn,document_number,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date FROM customer_payments WHERE ?1 IS NULL AND ?2 IS NULL ORDER BY posted_date DESC,id DESC"
    };
    let mut stmt=db.prepare(sql).map_err(err)?;
    let rows=stmt.query_map(params![from,to],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,payment_row(r,2)?))).map_err(err)?;
    for row in rows{
        let (id,supplier,p)=row.map_err(err)?;
        if is_own_payer(&p,&suppliers){continue;}
        let linked=if let Some(link)=links.get(&id){
            by_ref.get(link.reference.as_str()).and_then(|f|manual_reference(&p,&supplier,link,&[*f]))
        }else{
            p.invoice_number.as_deref().and_then(|n|groups.get(&normalize(n))).and_then(|candidates|matches_invoice(&p,&supplier,candidates.iter().copied()))
        };
        let Some(reference)=linked else{continue;};
        if !visible.contains(reference.as_str()){continue;}
        let Some(&fact)=by_ref.get(reference.as_str())else{continue;};
        if fact.is_null(){continue;}
        if fact["documentType"]=="invoice_factura_upd" || fact["totalMinor"].as_i64().unwrap_or(0)<=0{continue;}
        visit(fact,&p,links.contains_key(&id))?;
    }
    Ok(())
}

pub(super) fn linked_receipts(db:&Connection,facts:&[&Value],visible:&std::collections::BTreeSet<&str>,from:Option<&str>,to:Option<&str>)->Result<Value,String>{
    type Totals=BTreeMap<String,i64>;
    fn add(totals:&mut Totals,currency:&str,amount:i64)->Result<(),String>{
        let value=totals.entry(currency.to_string()).or_default();
        *value=value.checked_add(amount).ok_or("Слишком большая сумма оплат")?;
        Ok(())
    }
    let mut totals=Totals::new();
    let mut managers:BTreeMap<Option<i64>,(String,Totals)>=BTreeMap::new();
    let mut organizations:BTreeMap<Option<i64>,(String,Totals)>=BTreeMap::new();
    let mut count=0usize;
    let mut recent=Vec::new();
    visit_linked_receipts(db,facts,visible,from,to,|fact,p,manual|{
        let reference=fact["reference"].as_str().unwrap_or("");
        let manager_id=fact["managerId"].as_i64();
        let org_id=fact["organizationId"].as_i64();
        let manager=managers.entry(manager_id).or_insert_with(||(fact["managerName"].as_str().unwrap_or("Без ответственного").to_string(),Totals::new()));
        let org=organizations.entry(org_id).or_insert_with(||(fact["organizationName"].as_str().unwrap_or("Организация не определена").to_string(),Totals::new()));
        add(&mut totals,&p.currency,p.amount_minor)?;
        add(&mut manager.1,&p.currency,p.amount_minor)?;
        add(&mut org.1,&p.currency,p.amount_minor)?;
        count+=1;
        if recent.len()<100{recent.push(json!({"reference":reference,"number":fact["number"],"date":p.posted_date,"documentNumber":p.document_number,"currency":p.currency,"amountMinor":p.amount_minor,"organizationName":fact["organizationName"],"managerName":fact["managerName"],"manual":manual}));}
        Ok(())
    })?;
    fn distribution(rows:BTreeMap<Option<i64>,(String,Totals)>)->Vec<Value>{
        rows.into_iter().map(|(id,(name,totals))|json!({"id":id,"name":name,"totalsByCurrency":totals})).collect()
    }
    Ok(json!({"count":count,"totalsByCurrency":totals,"byManager":distribution(managers),"byOrganization":distribution(organizations),"recentPayments":recent}))
}

/// Aggregate all canonical customer invoices, not the limited recent-document list.
pub(super) fn organization_payment_summary(db:&Connection,organization_id:i64,facts:&[&Value])->Result<Value,String>{
    let mut selected:Vec<&Value>=facts.iter().copied().filter(|f| f["buyer"]["id"].as_i64()==Some(organization_id)
        && f["included"]==true && f["direction"]=="outgoing_confirmed"
        && f["documentType"]!="invoice_factura_upd").collect();
    selected.sort_by(|a,b| b["dateUtc"].as_i64().cmp(&a["dateUtc"].as_i64()).then_with(|| a["reference"].as_str().cmp(&b["reference"].as_str())));
    let visible:std::collections::BTreeSet<&str>=selected.iter().filter_map(|f|f["reference"].as_str()).collect();
    let recent_refs:std::collections::BTreeSet<&str>=selected.iter().take(6).filter_map(|f|f["reference"].as_str()).collect();
    let mut received:BTreeMap<String,i64>=BTreeMap::new();
    let mut evidence:BTreeMap<String,Vec<Value>>=BTreeMap::new();
    visit_linked_receipts(db,facts,&visible,None,None,|fact,p,manual|{
        let reference=fact["reference"].as_str().unwrap_or("");
        let value=received.entry(reference.to_string()).or_default();
        *value=value.checked_add(p.amount_minor).ok_or("Слишком большая сумма оплат")?;
        if recent_refs.contains(reference){
            evidence.entry(reference.to_string()).or_default().push(json!({"documentNumber":p.document_number,"bankNumber":p.bank_number,"date":p.posted_date,"amountMinor":p.amount_minor,"manual":manual}));
        }
        Ok(())
    })?;
    let mut totals:BTreeMap<String,(i64,i64,i64,usize,usize)>=BTreeMap::new();
    let mut recent=Vec::new();
    for (index,group) in selected.iter().enumerate(){
        let currency=group["currency"].as_str().unwrap_or("UNKNOWN");
        let total=group["totalMinor"].as_i64().unwrap_or(0);
        let reference=group["reference"].as_str().unwrap_or("");
        let amount=received.get(reference).copied().unwrap_or(0);
        let entry=totals.entry(currency.to_string()).or_default();
        entry.0=entry.0.checked_add(total).ok_or("Слишком большая сумма счетов")?;
        entry.1=entry.1.checked_add(amount).ok_or("Слишком большая сумма оплат")?;
        entry.2=entry.2.checked_add(amount.min(total.max(0))).ok_or("Слишком большая сумма покрытия")?;
        entry.3+=1;
        if amount>0 {entry.4+=1;}
        if index<6 {
            let state=if amount==0{"unknown"}else if amount<total{"partial"}else if amount==total{"paid"}else{"overpaid"};
            let mut payments=evidence.remove(reference).unwrap_or_default();
            payments.reverse();
            let status=json!({"state":state,"receivedMinor":amount,"totalMinor":total,"currency":currency,"payments":payments});
            recent.push(json!({"reference":group["reference"],"number":group["number"],"date":group["invoiceDate"],"currency":currency,"totalMinor":total,"payment":status}));
        }
    }
    let currencies:BTreeMap<_,_>=totals.into_iter().map(|(code,(issued,received,covered,count,matched))|(code,json!({"issuedMinor":issued,"receivedMinor":received,"coveredMinor":covered,"invoiceCount":count,"matchedInvoiceCount":matched}))).collect();
    Ok(json!({"totalsByCurrency":currencies,"recentInvoices":recent,"invoiceCount":selected.len()}))
}

fn review_page(db:&Connection,supplier:&str,before:Option<i64>)->Result<Value,String>{
    verify_supplier(db,supplier)?;
    let (facts,_)=super::commercial::canonical_invoices(db)?;
    let refs:Vec<&Value>=facts.iter().collect();
    let mut groups:BTreeMap<String,Vec<&Value>>=BTreeMap::new();
    for &f in &refs{if let Some(n)=f["number"].as_str(){groups.entry(normalize(n)).or_default().push(f);}}
    let links=manual_links(db)?;
    let suppliers=own_suppliers(db)?;
    let mut stmt=db.prepare("SELECT id,document_number,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date FROM customer_payments WHERE supplier_inn=?1 AND (?2 IS NULL OR id<?2) ORDER BY id DESC LIMIT 200").map_err(err)?;
    let rows=stmt.query_map(params![supplier,before],|r|Ok((r.get::<_,i64>(0)?,payment_row(r,1)?))).map_err(err)?;
    let mut scanned=0;let mut last=None;let mut items=Vec::new();
    for row in rows{
        let (id,p)=row.map_err(err)?;scanned+=1;last=Some(id);
        if is_own_payer(&p,&suppliers){continue;}
        let manual=links.get(&id);
        let auto=p.invoice_number.as_deref().and_then(|n|groups.get(&normalize(n))).and_then(|g|matches_invoice(&p,supplier,g.iter().copied()));
        if manual.is_none()&&auto.is_some(){continue;}
        let linked=manual.and_then(|link|manual_reference(&p,supplier,link,&refs));
        items.push(json!({"id":id,"payment":p,"manualReference":manual.map(|l|&l.reference),"valid":linked.is_some()}));
    }
    Ok(json!({"items":items,"nextCursor":if scanned==200{last}else{None}}))
}
fn load_payment(db:&Connection,id:i64)->Result<(String,Payment),String>{
    db.query_row("SELECT supplier_inn,document_number,bank_number,bank_date,posted_date,amount_minor,currency,payer,payer_inn,purpose,invoice_number,invoice_date FROM customer_payments WHERE id=?1",params![id],|r|Ok((r.get(0)?,payment_row(r,1)?))).map_err(err)
}
fn link_candidates(db:&Connection,id:i64,query:&str)->Result<Value,String>{
    let (supplier,p)=load_payment(db,id)?;
    let (facts,_)=super::commercial::canonical_invoices(db)?;
    let query=normalize(query);
    let mut candidates:Vec<_>=facts.iter().filter(|f|manual_eligible(&p,&supplier,f)&&
        (query.is_empty()||f["number"].as_str().is_some_and(|n|normalize(n).contains(&query)))).collect();
    candidates.sort_by(|a,b|b["invoiceDate"].as_str().cmp(&a["invoiceDate"].as_str()).then_with(||a["reference"].as_str().cmp(&b["reference"].as_str())));
    let count=candidates.len();
    let items:Vec<_>=candidates.into_iter().take(100).map(|f|json!({"reference":f["reference"],"number":f["number"],"date":f["invoiceDate"],"totalMinor":f["totalMinor"],"currency":f["currency"],"buyer":f["buyer"]["name"]})).collect();
    Ok(json!({"items":items,"total":count}))
}
fn change_link(db:&mut Connection,id:i64,reference:Option<&str>,expected:Option<&str>,reason:&str)->Result<(),String>{
    let reason=reason.trim();
    if reason.is_empty()||reason.len()>2048{return Err("Укажите основание (до 2048 байт)".into());}
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let (supplier,p)=load_payment(&tx,id)?;
    verify_supplier(&tx,&supplier)?;
    let existing:Option<String>=tx.query_row("SELECT invoice_reference FROM payment_manual_links WHERE payment_id=?1",params![id],|r|r.get(0)).optional().map_err(err)?;
    if existing.as_deref()!=expected{return Err("Связь уже изменилась. Обновите список.".into());}
    if let Some(reference)=reference{
        if existing.is_some(){return Err("Сначала отмените прежнюю ручную связь".into());}
        if is_own_payer(&p,&own_suppliers(&tx)?){return Err("Собственный перевод".into());}
        let (facts,_)=super::commercial::canonical_invoices(&tx)?;
        if matches_invoice(&p,&supplier,&facts).is_some(){return Err("Платёж уже связан автоматически. Обновите список.".into());}
        let mut candidates=facts.iter().filter(|f|f["reference"].as_str()==Some(reference));
        let fact=candidates.next().ok_or("Счёт больше не найден")?;
        if candidates.next().is_some()||!manual_eligible(&p,&supplier,fact){return Err("Счёт не соответствует получателю, покупателю, валюте или дате платежа".into());}
        tx.execute("INSERT INTO payment_manual_links(payment_id,invoice_reference,buyer_inn,invoice_date,reason) VALUES(?1,?2,?3,?4,?5)",params![id,reference,fact["buyer"]["inn"].as_str(),fact["invoiceDate"].as_str(),reason]).map_err(err)?;
        tx.execute("INSERT INTO payment_link_history(payment_id,invoice_reference,action,reason) VALUES(?1,?2,'link',?3)",params![id,reference,reason]).map_err(err)?;
    }else{
        let old=existing.ok_or("Нет ручной связи")?;
        tx.execute("DELETE FROM payment_manual_links WHERE payment_id=?1",params![id]).map_err(err)?;
        tx.execute("INSERT INTO payment_link_history(payment_id,invoice_reference,action,reason) VALUES(?1,?2,'unlink',?3)",params![id,old,reason]).map_err(err)?;
    }
    tx.commit().map_err(err)
}
#[tauri::command(async)]
pub(super) fn payment_review_page(supplier_inn:String,before:Option<i64>,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(err)?;
    let result=review_page(&tx,&supplier_inn,before)?;
    tx.commit().map_err(err)?;Ok(result)
}
#[tauri::command(async)]
pub(super) fn payment_link_candidates(payment_id:i64,query:String,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx=db.unchecked_transaction().map_err(err)?;
    let result=link_candidates(&tx,payment_id,&query)?;
    tx.commit().map_err(err)?;Ok(result)
}
#[tauri::command(async)]
pub(super) fn payment_change_link(payment_id:i64,reference:Option<String>,expected:Option<String>,reason:String,app_handle:tauri::AppHandle)->Result<(),String>{
    change_link(&mut super::open_cache(&super::cache_path(&app_handle)?)?,payment_id,reference.as_deref(),expected.as_deref(),&reason)
}
#[tauri::command(async)]
pub(super) fn payment_link_history(payment_id:i64,app_handle:tauri::AppHandle)->Result<Vec<Value>,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    let mut stmt=db.prepare("SELECT invoice_reference,action,reason,created_at FROM payment_link_history WHERE payment_id=?1 ORDER BY id DESC LIMIT 100").map_err(err)?;
    let rows=stmt.query_map(params![payment_id],|r|Ok(json!({"reference":r.get::<_,String>(0)?,"action":r.get::<_,String>(1)?,"reason":r.get::<_,String>(2)?,"createdAt":r.get::<_,i64>(3)?}))).map_err(err)?;
    rows.collect::<Result<Vec<_>,_>>().map_err(err)
}

#[tauri::command(async)]
pub(super) fn payment_correct_xlsx(bytes:Vec<u8>,supplier_inn:String,report_hash:String,payment_id:i64,old_fingerprint:String,new_fingerprint:String,reason:String,app_handle:tauri::AppHandle)->Result<(),String>{
    correct_payment(&mut super::open_cache(&super::cache_path(&app_handle)?)?,bytes,&supplier_inn,&report_hash,payment_id,&old_fingerprint,&new_fingerprint,&reason)
}
#[tauri::command(async)]
pub(super) fn payment_correction_history(supplier_inn:String,before:Option<i64>,app_handle:tauri::AppHandle)->Result<Value,String>{
    let db=super::open_cache(&super::cache_path(&app_handle)?)?;
    verify_supplier(&db,&supplier_inn)?;
    let mut stmt=db.prepare("SELECT h.id,h.old_payload,h.new_payload,h.reason,h.created_at FROM payment_correction_history h JOIN customer_payments p ON p.id=h.payment_id WHERE p.supplier_inn=?1 AND (?2 IS NULL OR h.id<?2) ORDER BY h.id DESC LIMIT 50").map_err(err)?;
    let rows=stmt.query_map(params![supplier_inn,before],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,i64>(4)?))).map_err(err)?;
    let mut items=Vec::new();let mut last=None;
    for row in rows{let (id,old,new,reason,created_at)=row.map_err(err)?;last=Some(id);items.push(json!({"id":id,"old":serde_json::from_str::<Value>(&old).map_err(err)?,"new":serde_json::from_str::<Value>(&new).map_err(err)?,"reason":reason,"createdAt":created_at}));}
    Ok(json!({"nextCursor":if items.len()==50{last}else{None},"items":items}))
}
#[tauri::command(async)]
pub(super) fn payment_import_suppliers(app_handle:tauri::AppHandle)->Result<Vec<Value>,String>{
    own_suppliers(&super::open_cache(&super::cache_path(&app_handle)?)?)
}
#[tauri::command(async)]
pub(super) fn payment_import_xlsx(bytes:Vec<u8>,supplier_inn:String,commit:bool,expected_hash:Option<String>,app_handle:tauri::AppHandle)->Result<Value,String>{
    import_report(&mut super::open_cache(&super::cache_path(&app_handle)?)?,bytes,&supplier_inn,commit,expected_hash.as_deref())
}

#[cfg(test)]
mod tests{
    use super::*;
    fn fixture_xlsx(rows:&[Vec<&str>])->Vec<u8>{
        use std::io::{Cursor,Write};
        let mut zip=zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut sheet=String::from(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#);
        for (i,row) in rows.iter().enumerate(){
            let n=i+1;
            sheet.push_str(&format!("<row r=\"{n}\">"));
            for (j,cell) in row.iter().enumerate(){
                if cell.is_empty(){continue;}
                let col=(b'A'+j as u8) as char;
                let escaped=cell.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;");
                sheet.push_str(&format!("<c r=\"{col}{n}\" t=\"inlineStr\"><is><t>{escaped}</t></is></c>"));
            }
            sheet.push_str("</row>");
        }
        sheet.push_str("</sheetData></worksheet>");
        let files=[
          ("[Content_Types].xml",r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
          ("_rels/.rels",r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
          ("xl/workbook.xml",r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Payments" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
          ("xl/_rels/workbook.xml.rels",r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
          ("xl/worksheets/sheet1.xml",sheet.as_str())
        ];
        for (name,xml) in files{zip.start_file(name,zip::write::SimpleFileOptions::default()).unwrap();zip.write_all(xml.as_bytes()).unwrap();}
        zip.finish().unwrap().into_inner()
    }
    fn header()->Vec<&'static str>{vec!["Есть ошибки проверки контрагентов","Номер","Проведено банком","Поступление","Списание","Валюта","Назначение платежа","Контрагент","Операция","Номер по банку","Дата по банку"]}
    fn receipt(number:&'static str,bank:&'static str,amount:&'static str)->Vec<&'static str>{
        vec!["Нет",number,"07.12.2026",amount,"","RUB","Оплата по счёту УТ-123 от 04.12.2026","Покупатель ООО","Поступление оплаты от клиента",bank,"07.12.2026"]
    }
    #[test]
    fn xlsx_preview_commit_reimport_and_conflict_are_transactional(){
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute_batch("DROP TABLE payment_correction_history; DROP TABLE payment_link_history; DROP TABLE payment_manual_links; DROP TABLE customer_payments; DROP TABLE payment_import_batches; DELETE FROM storage_migrations WHERE version>=35; PRAGMA user_version=34;").unwrap();
        db=super::super::commercial_memory::migrate(db).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version",[],|r|r.get::<_,i64>(0)).unwrap(),super::super::commercial_memory::SCHEMA_VERSION);
        db.execute_batch("INSERT INTO organizations(id,inn,name) VALUES(1,'0000000000','Тестовый поставщик ООО'); INSERT INTO own_organizations(organization_id) VALUES(1);").unwrap();
        let mut deposit=receipt("TEST-2","2","999.00");deposit[6]="Возврат средств по депозитному договору";
        let mut unposted=receipt("TEST-3","3","100.00");unposted[2]="";
        let mut expense=receipt("TEST-4","4","100.00");expense[8]="Оплата поставщику";
        let file=fixture_xlsx(&[header(),receipt("TEST-1","1","50.00"),deposit,unposted,expense]);
        let preview=import_report(&mut db,file.clone(),"0000000000",false,None).unwrap();
        assert_eq!(preview["rows"],4);
        assert_eq!(preview["newCount"],1);
        assert_eq!(preview["ignored"]["non_customer"],1);
        assert_eq!(preview["ignored"]["not_posted"],1);
        assert_eq!(preview["ignored"]["other_operation"],1);
        assert_eq!(preview["unallocated"],1);
        let count=|db:&Connection|db.query_row("SELECT count(*) FROM customer_payments",[],|r|r.get::<_,i64>(0)).unwrap();
        assert_eq!(count(&db),0);
        assert!(import_report(&mut db,file.clone(),"0000000000",true,Some("wrong")).is_err());
        let hash=preview["reportHash"].as_str().unwrap();
        assert_eq!(import_report(&mut db,file.clone(),"0000000000",true,Some(hash)).unwrap()["inserted"],1);
        assert_eq!(count(&db),1);
        assert_eq!(import_report(&mut db,file,"0000000000",true,Some(hash)).unwrap()["duplicates"],1);
        let second=fixture_xlsx(&[header(),receipt("TEST-1","1","50.00"),receipt("TEST-5","5","50.00")]);
        let hash=super::super::ocr::sha256_hex(&second);
        assert_eq!(import_report(&mut db,second,"0000000000",true,Some(&hash)).unwrap()["inserted"],1);
        let changed=fixture_xlsx(&[header(),receipt("TEST-1","1","55.00"),receipt("TEST-6","6","20.00")]);
        let hash=super::super::ocr::sha256_hex(&changed);
        assert!(import_report(&mut db,changed,"0000000000",true,Some(&hash)).is_err());
        assert_eq!(count(&db),2);
        let renumbered=fixture_xlsx(&[header(),receipt("TEST-7","1","50.00")]);
        let hash=super::super::ocr::sha256_hex(&renumbered);
        assert!(import_report(&mut db,renumbered,"0000000000",true,Some(&hash)).is_err());
        let fact=json!({"reference":"invoice:1:УТ-123","included":true,"direction":"outgoing_confirmed","number":"УТ-123","invoiceDate":"2026-12-04","totalMinor":10000,"currency":"RUB","supplier":{"inn":"0000000000"},"buyer":{"name":"ООО «Покупатель»","inn":"1111111111"}});
        assert_eq!(invoice_payment_status(&db,&fact,&[fact.clone()]).unwrap()["state"],"paid");
        let mut larger=fact.clone();larger["totalMinor"]=json!(20000);
        assert_eq!(invoice_payment_status(&db,&larger,&[larger.clone()]).unwrap()["state"],"partial");
        assert_eq!(invoice_payment_status(&db,&fact,&[fact.clone(),fact.clone()]).unwrap()["state"],"unknown");
    }
    #[test]
    fn reviewed_correction_preserves_identity_and_blocks_stale_export(){
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute_batch("INSERT INTO organizations(id,inn,name) VALUES(1,'0000000000','Тестовый поставщик ООО'); INSERT INTO own_organizations(organization_id) VALUES(1);").unwrap();
        let original=fixture_xlsx(&[header(),receipt("TEST-1","1","50.00")]);
        let hash=super::super::ocr::sha256_hex(&original);
        import_report(&mut db,original.clone(),"0000000000",true,Some(&hash)).unwrap();
        let revised=fixture_xlsx(&[header(),receipt("TEST-1","1","75.00")]);
        let preview=import_report(&mut db,revised.clone(),"0000000000",false,None).unwrap();
        let c=&preview["corrections"][0];
        let id=c["id"].as_i64().unwrap();
        let old=c["oldFingerprint"].as_str().unwrap();
        let new=c["newFingerprint"].as_str().unwrap();
        let hash=preview["reportHash"].as_str().unwrap();
        assert!(correct_payment(&mut db,revised.clone(),"0000000000",hash,id,"stale",new,"test").is_err());
        correct_payment(&mut db,revised.clone(),"0000000000",hash,id,old,new,"test").unwrap();
        assert_eq!(load_payment(&db,id).unwrap().1.amount_minor,7500);
        assert_eq!(db.query_row("SELECT count(*) FROM customer_payments",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(db.query_row("SELECT count(*) FROM payment_correction_history",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(import_report(&mut db,revised,"0000000000",false,None).unwrap()["duplicates"],1);
        let stale=import_report(&mut db,original,"0000000000",false,None).unwrap();
        assert_eq!(stale["conflicts"],1);
        assert_eq!(stale["corrections"].as_array().unwrap().len(),0);
    }
    #[test]
    fn manual_link_has_single_owner_in_invoice_and_period_analytics(){
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute_batch("INSERT INTO organizations(id,inn,name) VALUES(1,'0000000000','Тестовый поставщик ООО'); INSERT INTO own_organizations(organization_id) VALUES(1);").unwrap();
        let file=fixture_xlsx(&[header(),receipt("TEST-1","1","50.00")]);
        let hash=super::super::ocr::sha256_hex(&file);
        import_report(&mut db,file,"0000000000",true,Some(&hash)).unwrap();
        let id:i64=db.query_row("SELECT id FROM customer_payments",[],|r|r.get(0)).unwrap();
        let auto=json!({"reference":"invoice:auto","included":true,"direction":"outgoing_confirmed","documentType":"payment_invoice","number":"УТ-123","invoiceDate":"2026-12-04","totalMinor":10000,"currency":"RUB","supplier":{"inn":"0000000000"},"buyer":{"name":"ООО «Покупатель»","inn":"1111111111"},"organizationId":2,"managerId":7});
        let mut manual=auto.clone();manual["reference"]=json!("invoice:manual");manual["number"]=json!("УТ-124");
        let facts=vec![auto.clone(),manual.clone()];
        let refs:Vec<&Value>=facts.iter().collect();
        let scope=std::collections::BTreeSet::from(["invoice:auto","invoice:manual"]);
        assert_eq!(invoice_payment_status(&db,&auto,&facts).unwrap()["receivedMinor"],5000);
        // Seed an existing manual decision, then let an automatic match appear.
        db.execute("INSERT INTO payment_manual_links(payment_id,invoice_reference,buyer_inn,invoice_date,reason) VALUES(?1,'invoice:manual','1111111111','2026-12-04','test')",params![id]).unwrap();
        assert_eq!(invoice_payment_status(&db,&auto,&facts).unwrap()["receivedMinor"],0);
        assert_eq!(invoice_payment_status(&db,&manual,&facts).unwrap()["receivedMinor"],5000);
        let all=linked_receipts(&db,&refs,&scope,Some("2026-12-07"),Some("2026-12-07")).unwrap();
        assert_eq!(all["count"],1);
        assert_eq!(all["totalsByCurrency"]["RUB"],5000);
        assert_eq!(all["recentPayments"][0]["reference"],"invoice:manual");
        assert_eq!(linked_receipts(&db,&refs,&scope,None,Some("2026-12-06")).unwrap()["count"],0);
        let restricted=std::collections::BTreeSet::from(["invoice:auto"]);
        assert_eq!(linked_receipts(&db,&refs,&restricted,None,None).unwrap()["count"],0);
        let mut changed=manual.clone();changed["buyer"]["inn"]=json!("2222222222");
        let invalid=vec![auto.clone(),changed];
        assert_eq!(invoice_payment_status(&db,&manual,&invalid).unwrap()["receivedMinor"],0);
        let invalid_refs:Vec<&Value>=invalid.iter().collect();
        assert_eq!(linked_receipts(&db,&invalid_refs,&scope,None,None).unwrap()["count"],0);
        assert!(change_link(&mut db,id,None,Some("wrong"),"test").is_err());
        change_link(&mut db,id,None,Some("invoice:manual"),"test").unwrap();
        assert_eq!(invoice_payment_status(&db,&auto,&facts).unwrap()["receivedMinor"],5000);
        assert_eq!(db.query_row("SELECT count(*) FROM payment_link_history",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    }
    #[test]
    fn correction_cannot_use_conflicting_bank_rows_and_preserves_or_revokes_manual_link(){
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute_batch("INSERT INTO organizations(id,inn,name) VALUES(1,'0000000000','Тестовый поставщик ООО'); INSERT INTO own_organizations(organization_id) VALUES(1);").unwrap();
        let file=fixture_xlsx(&[header(),receipt("TEST-1","1","50.00")]);
        let hash=super::super::ocr::sha256_hex(&file);
        import_report(&mut db,file,"0000000000",true,Some(&hash)).unwrap();
        let id:i64=db.query_row("SELECT id FROM customer_payments",[],|r|r.get(0)).unwrap();
        db.execute("INSERT INTO payment_manual_links(payment_id,invoice_reference,buyer_inn,invoice_date,reason) VALUES(?1,'invoice:manual','1111111111','2026-12-04','test')",params![id]).unwrap();
        let conflicting=fixture_xlsx(&[header(),receipt("TEST-1","1","75.00"),receipt("TEST-2","1","75.00")]);
        let parsed=parse_xlsx(conflicting.clone()).unwrap();
        let old=load_payment(&db,id).unwrap().1.fingerprint().unwrap();
        let new=parsed.payments[0].fingerprint().unwrap();
        let hash=super::super::ocr::sha256_hex(&conflicting);
        assert!(correct_payment(&mut db,conflicting,"0000000000",&hash,id,&old,&new,"test").is_err());
        assert_eq!(load_payment(&db,id).unwrap().1.amount_minor,5000);
        let revised=fixture_xlsx(&[header(),receipt("TEST-1","1","75.00")]);
        let hash=super::super::ocr::sha256_hex(&revised);
        correct_payment(&mut db,revised,"0000000000",&hash,id,&old,&new,"test").unwrap();
        assert_eq!(manual_links(&db).unwrap().len(),1);
        let mut row=receipt("TEST-1","1","75.00");row[6]="Оплата по счёту УТ-124 от 04.12.2026";
        let revised=fixture_xlsx(&[header(),row]);
        let hash=super::super::ocr::sha256_hex(&revised);
        let new2=parse_xlsx(revised.clone()).unwrap().payments[0].fingerprint().unwrap();
        correct_payment(&mut db,revised,"0000000000",&hash,id,&new,&new2,"test").unwrap();
        assert!(manual_links(&db).unwrap().is_empty());
        assert_eq!(db.query_row("SELECT count(*) FROM payment_link_history",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(db.query_row("SELECT count(*) FROM payment_correction_history",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    }
    #[test]
    fn russian_amounts_and_invoice_dates_are_exact(){
        assert_eq!(amount("12 300,05"),Some(1230005));
        assert_eq!(amount("1.234"),None);
        assert_eq!(invoice_hint("Оплата по счёту NУТ-123.ОТ 4 ДЕКАБРЯ 2026 г."),(Some("УТ-123".into()),Some("2026-12-04".into())));
        assert_eq!(invoice_hint("Оплата УТ-123 от 04.12.26").1,Some("2026-12-04".into()));
        assert_eq!(invoice_hint("Оплата УТ-123 от 7 декабря").1,None);
        assert_eq!(invoice_hint("УТ-123 и УТ-124"),(None,None));
        assert!(non_customer("Возврат средств по депозитному договору"));
        assert!(date("31.02.2026").is_none());
    }
    #[test]
    fn exact_customer_currency_and_date_only_no_ambiguous_allocation(){
        let p=Payment{document_number:"TEST-1".into(),bank_number:"1".into(),bank_date:"2026-12-07".into(),posted_date:"2026-12-07".into(),amount_minor:5000,currency:"RUB".into(),payer:"Покупатель ООО".into(),payer_inn:None,purpose:"Оплата УТ-123 от 04.12.2026".into(),invoice_number:Some("УТ-123".into()),invoice_date:Some("2026-12-04".into())};
        let fact=json!({"reference":"invoice:1:УТ-123","included":true,"direction":"outgoing_confirmed","number":"УТ-123","invoiceDate":"2026-12-04","totalMinor":10000,"currency":"RUB","supplier":{"inn":"0000000000"},"buyer":{"name":"ООО «Покупатель»","inn":"1111111111"}});
        assert_eq!(matches_invoice(&p,"0000000000",&[fact.clone()]),Some("invoice:1:УТ-123".into()));
        assert!(matches_invoice(&p,"0000000000",&[fact.clone(),fact.clone()]).is_none());
        let mut wrong=p.clone();wrong.currency="EUR".into();
        assert!(matches_invoice(&wrong,"0000000000",&[fact.clone()]).is_none());
        wrong=p.clone();wrong.payer="Другой ООО".into();
        assert!(matches_invoice(&wrong,"0000000000",&[fact]).is_none());
    }
}
