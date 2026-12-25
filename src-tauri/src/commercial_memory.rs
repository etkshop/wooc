//! Rebuildable canonical commercial projection. The original CRM, invoice
//! and document rows remain authoritative; an invalidated cache is never read.
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::Value;

pub(super) const SCHEMA_VERSION: i64 = 33;
const MAX_ENTRY: usize = 128 * 1024;
const MAX_PAYLOAD_BYTES: i64 = 32 * 1024 * 1024;
const MAX_LIVE_KEYS: usize = 16;
type Facts = (Vec<Value>, Vec<Value>);

#[derive(Clone, Copy)]
enum Kind { Invoice, Sales }

impl Kind {
    fn name(self) -> &'static str { match self { Self::Invoice=>"invoice", Self::Sales=>"sales" } }
    fn keys(self) -> &'static str {
        match self {
            Self::Invoice=>"SELECT DISTINCT number AS entity_key FROM invoices",
            Self::Sales=>"SELECT CAST(id AS TEXT) AS entity_key FROM sales_requests",
        }
    }
    fn live(self, db: &Connection, key: Option<&str>) -> Result<Facts,String> {
        match self {
            Self::Invoice=>super::commercial::canonical_invoices_live(db,key),
            Self::Sales=>super::commercial::canonical_sales_live(db,key.map(str::parse::<i64>).transpose().map_err(|e|e.to_string())?),
        }
    }
}

fn err(e: impl ToString)->String {e.to_string()}

// Generate narrow invalidation triggers from fixed schema identifiers only.
// BEFORE is intentional: old foreign-key mappings are still available.
fn invalidate(kind: &str, select: &str)->String {
    format!("DELETE FROM commercial_fact_cache WHERE kind='{kind}' AND entity_key IN ({select});")
}

fn trigger(db: &Connection, table: &str, event: &str, condition: &str, sql: &str)->Result<(),String> {
    let name=format!("commercial_cache_{table}_{}",event.split_whitespace().next().unwrap_or("").to_ascii_lowercase());
    db.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS {name} BEFORE {event} ON {table} {condition} BEGIN {sql} END;")).map_err(err)
}

fn install_triggers(db: &Connection)->Result<(),String>{
    // Direct and dependent rows. On UPDATE both old and new parent keys
    // are invalidated. REPLACE by primary key also invalidates the old row.
    for (table,kind,key_query,old_query) in [
        ("invoices","invoice","SELECT {r}.number","SELECT number FROM invoices WHERE id={r}.id"),
        ("invoice_revisions","invoice","SELECT number FROM invoices WHERE id={r}.invoice_id","SELECT i.number FROM invoice_revisions v JOIN invoices i ON i.id=v.invoice_id WHERE v.id={r}.id"),
        ("invoice_items","invoice","SELECT i.number FROM invoice_revisions v JOIN invoices i ON i.id=v.invoice_id WHERE v.id={r}.revision_id","SELECT i.number FROM invoice_items t JOIN invoice_revisions v ON v.id=t.revision_id JOIN invoices i ON i.id=v.invoice_id WHERE t.id={r}.id"),
        ("invoice_sources","invoice","SELECT i.number FROM invoice_revisions v JOIN invoices i ON i.id=v.invoice_id WHERE v.id={r}.revision_id","SELECT i.number FROM invoice_sources s JOIN invoice_revisions v ON v.id=s.revision_id JOIN invoices i ON i.id=v.invoice_id WHERE s.id={r}.id"),
        ("sales_requests","sales","SELECT CAST({r}.id AS TEXT)","SELECT CAST(id AS TEXT) FROM sales_requests WHERE id={r}.id"),
        ("sales_request_items","sales","SELECT CAST({r}.request_id AS TEXT)","SELECT CAST(request_id AS TEXT) FROM sales_request_items WHERE id={r}.id"),
        ("sales_request_sources","sales","SELECT CAST({r}.request_id AS TEXT)","SELECT CAST(request_id AS TEXT) FROM sales_request_sources WHERE id={r}.id"),
        ("sales_item_evidence","sales","SELECT CAST(request_id AS TEXT) FROM sales_request_items WHERE id={r}.item_id","SELECT CAST(i.request_id AS TEXT) FROM sales_item_evidence e JOIN sales_request_items i ON i.id=e.item_id WHERE e.id={r}.id"),
        ("document_classifications","sales","SELECT CAST(id AS TEXT) FROM sales_requests WHERE document_id={r}.document_id","SELECT CAST(s.id AS TEXT) FROM document_classifications c JOIN sales_requests s ON s.document_id=c.document_id WHERE c.id={r}.id"),
        ("sales_manual_edits","sales","SELECT CAST(id AS TEXT) FROM sales_requests WHERE document_id={r}.document_id","SELECT CAST(id AS TEXT) FROM sales_requests WHERE document_id={r}.document_id"),
        ("analysis_runs","sales","SELECT CAST(id AS TEXT) FROM sales_requests WHERE analysis_run_id={r}.id","SELECT CAST(id AS TEXT) FROM sales_requests WHERE analysis_run_id={r}.id"),
        ("document_extractions","sales","SELECT CAST(id AS TEXT) FROM sales_requests WHERE document_id={r}.document_id","SELECT CAST(s.id AS TEXT) FROM document_extractions e JOIN sales_requests s ON s.document_id=e.document_id WHERE e.id={r}.id"),
        ("document_blocks","sales","SELECT CAST(s.id AS TEXT) FROM document_extractions e JOIN sales_requests s ON s.document_id=e.document_id WHERE e.id={r}.extraction_id","SELECT CAST(s.id AS TEXT) FROM document_blocks b JOIN document_extractions e ON e.id=b.extraction_id JOIN sales_requests s ON s.document_id=e.document_id WHERE b.id={r}.id"),
    ] {
        let old=invalidate(kind,&key_query.replace("{r}","OLD"));
        let new=invalidate(kind,&key_query.replace("{r}","NEW"));
        let replaced=invalidate(kind,&old_query.replace("{r}","NEW"));
        trigger(db,table,"INSERT","",&format!("{replaced}{new}"))?;
        trigger(db,table,"UPDATE","",&format!("{old}{new}"))?;
        trigger(db,table,"DELETE","",&old)?;
    }
    let org=|r:&str|invalidate("invoice",&format!("SELECT number FROM invoices WHERE supplier_id={r}.id UNION SELECT i.number FROM invoice_revisions v JOIN invoices i ON i.id=v.invoice_id WHERE v.buyer_id={r}.id"));
    trigger(db,"organizations","UPDATE OF id,inn,name","WHEN OLD.id IS NOT NEW.id OR OLD.inn IS NOT NEW.inn OR OLD.name IS NOT NEW.name",&format!("{}{}",org("OLD"),org("NEW")))?;
    trigger(db,"organizations","INSERT","",&org("NEW"))?;
    trigger(db,"organizations","DELETE","",&org("OLD"))?;

    fn message_effect(select: &str)->String {
        let invoice=format!("SELECT i.number FROM invoice_sources s JOIN invoice_revisions v ON v.id=s.revision_id JOIN invoices i ON i.id=v.invoice_id WHERE s.message_id IN ({select})");
        let sales=format!("SELECT CAST(request_id AS TEXT) FROM sales_request_sources WHERE message_id IN ({select})");
        format!("{}{}",invalidate("invoice",&invoice),invalidate("sales",&sales))
    }
    let loc=|r:&str|format!("SELECT message_id FROM mail_locations WHERE account={r}.account AND folder={r}.folder AND validity={r}.validity AND uid={r}.uid");
    let location_effect=|r:&str|message_effect(&format!("SELECT {r}.message_id UNION {}",loc(r)));
    for (event,sql) in [
        ("INSERT",location_effect("NEW")),
        ("UPDATE",format!("{}{}",location_effect("OLD"),location_effect("NEW"))),
        ("DELETE",location_effect("OLD")),
    ] {trigger(db,"mail_locations",event,"",&sql)?;}
    let header=|r:&str|message_effect(&loc(r));
    trigger(db,"headers","INSERT","",&header("NEW"))?;
    trigger(db,"headers","DELETE","",&header("OLD"))?;
    // Reading/starred/preview changes do not change canonical direction.
    trigger(db,"headers","UPDATE","WHEN OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid OR json_extract(OLD.payload,'$.address') IS NOT json_extract(NEW.payload,'$.address')",&format!("{}{}",header("OLD"),header("NEW")))?;
    trigger(db,"local_mail","INSERT","",&header("NEW"))?;
    trigger(db,"local_mail","DELETE","",&header("OLD"))?;
    trigger(db,"local_mail","UPDATE","WHEN OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid OR OLD.date_utc IS NOT NEW.date_utc",&format!("{}{}",header("OLD"),header("NEW")))?;
    let mail=|r:&str|message_effect(&format!("SELECT {r}.id"));
    trigger(db,"mail_messages","UPDATE OF id,account","WHEN OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account",&format!("{}{}",mail("OLD"),mail("NEW")))?;
    trigger(db,"mail_messages","DELETE","",&mail("OLD"))?;
    trigger(db,"mail_messages","INSERT","",&mail("NEW"))?;
    Ok(())
}

pub(super) fn migrate(mut db:Connection)->Result<Connection,String>{
    let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).map_err(err)?;
    if version>=SCHEMA_VERSION{return Ok(db);}
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
    let version:i64=tx.query_row("PRAGMA user_version",[],|r|r.get(0)).map_err(err)?;
    if version<SCHEMA_VERSION {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS commercial_fact_cache(
                kind TEXT NOT NULL CHECK(kind IN ('invoice','sales')),
                entity_key TEXT NOT NULL,
                payload TEXT,
                payload_bytes INTEGER NOT NULL DEFAULT 0 CHECK(payload_bytes>=0),
                PRIMARY KEY(kind,entity_key)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS commercial_invoice_number ON invoices(number);
             CREATE INDEX IF NOT EXISTS commercial_sales_source_message ON sales_request_sources(message_id);
             CREATE INDEX IF NOT EXISTS commercial_sales_run ON sales_requests(analysis_run_id);
             CREATE INDEX IF NOT EXISTS commercial_invoice_buyer ON invoice_revisions(buyer_id);
             INSERT OR IGNORE INTO storage_migrations(version) VALUES(33);
             PRAGMA user_version=33;"
        ).map_err(err)?;
        install_triggers(&tx)?;
    }
    tx.commit().map_err(err)?;
    Ok(db)
}

fn missing_keys(db:&Connection,kind:Kind,limit:usize,worker:bool)->Result<Vec<String>,String>{
    let sql=format!("SELECT k.entity_key FROM ({}) k LEFT JOIN commercial_fact_cache c ON c.kind=?1 AND c.entity_key=k.entity_key WHERE {} ORDER BY k.entity_key LIMIT ?2",
        kind.keys(),if worker {"c.entity_key IS NULL"}else{"c.payload IS NULL"});
    let mut stmt=db.prepare(&sql).map_err(err)?;
    let rows=stmt.query_map(params![kind.name(),limit as i64],|r|r.get(0)).map_err(err)?;
    rows.collect::<Result<Vec<_>,_>>().map_err(err)
}

fn sort_facts(kind:Kind,facts:&mut Facts){
    // Preserve the live canonical ordering across independently cached groups.
    match kind {
        Kind::Sales=>facts.0.sort_by_key(|v|v["requestId"].as_i64().unwrap_or(0)),
        Kind::Invoice=>{
            let key=|v:&Value|(
                v["accountKey"].as_str().unwrap_or("").to_string(),
                v["supplier"]["id"].as_i64().unwrap_or(0),
                v["number"].as_str().unwrap_or("").to_string(),
                v["buyer"]["id"].as_i64().unwrap_or(0),
                v["year"].as_str().unwrap_or("").to_string(),
                v["currency"].as_str().unwrap_or("").to_string()
            );
            facts.0.sort_by_cached_key(key);
        }
    }
    let rank:std::collections::BTreeMap<&str,usize>=facts.0.iter().enumerate().filter_map(|(i,f)|Some((f["reference"].as_str()?,i))).collect();
    facts.1.sort_by_key(|v|v["reference"].as_str().and_then(|r|rank.get(r)).copied().unwrap_or(usize::MAX));
}

fn read_snapshot(db:&Connection,kind:Kind)->Result<Facts,String>{
    let missing=missing_keys(db,kind,MAX_LIVE_KEYS+1,false)?;
    // During initial backfill the old bulk builder is cheaper than thousands
    // of small queries. Never hide an unprocessed or oversized source.
    if missing.len()>MAX_LIVE_KEYS{return kind.live(db,None);}
    let sql=format!("SELECT c.payload FROM ({}) k JOIN commercial_fact_cache c ON c.kind=?1 AND c.entity_key=k.entity_key WHERE c.payload IS NOT NULL",kind.keys());
    let mut result:Facts=(Vec::new(),Vec::new());
    {
        let mut stmt=db.prepare(&sql).map_err(err)?;
        let rows=stmt.query_map([kind.name()],|r|r.get::<_,String>(0)).map_err(err)?;
        for row in rows {
            let raw=row.map_err(err)?;
            let Ok((mut facts,mut review))=serde_json::from_str::<Facts>(&raw) else {
                // A cache is disposable; a corrupt payload must not hide data.
                return kind.live(db,None);
            };
            result.0.append(&mut facts);result.1.append(&mut review);
        }
    }
    for key in missing {
        let (mut facts,mut review)=kind.live(db,Some(&key))?;
        result.0.append(&mut facts);result.1.append(&mut review);
    }
    sort_facts(kind,&mut result);
    Ok(result)
}

fn read(db:&Connection,kind:Kind)->Result<Facts,String>{
    let installed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='commercial_fact_cache')",[],|r|r.get(0)).map_err(err)?;
    if !installed{return kind.live(db,None);}
    // Cache lookup and fallback must see the same SQLite snapshot, even
    // when the background worker or an incoming mail commits concurrently.
    if db.is_autocommit(){
        let tx=db.unchecked_transaction().map_err(err)?;
        let result=read_snapshot(&tx,kind)?;
        tx.commit().map_err(err)?;
        Ok(result)
    }else{read_snapshot(db,kind)}
}

pub(super) fn read_invoices(db:&Connection)->Result<Facts,String>{read(db,Kind::Invoice)}
pub(super) fn read_sales(db:&Connection)->Result<Facts,String>{read(db,Kind::Sales)}

fn fill_one(db:&mut Connection,kind:Kind)->Result<bool,String>{
    // A deferred transaction keeps the read and eventual write atomic
    // without holding the writer lock during parsing. A concurrent change
    // may make SQLite reject the upgrade; the next pass safely retries.
    let tx=db.transaction_with_behavior(TransactionBehavior::Deferred).map_err(err)?;
    let Some(key)=missing_keys(&tx,kind,1,true)?.into_iter().next() else{return Ok(false);};
    let facts=kind.live(&tx,Some(&key))?;
    let payload=serde_json::to_string(&facts).map_err(err)?;
    let used:i64=tx.query_row("SELECT coalesce(sum(payload_bytes),0) FROM commercial_fact_cache",[],|r|r.get(0)).map_err(err)?;
    let len=payload.len();
    let payload=(len<=MAX_ENTRY && used.saturating_add(len as i64)<=MAX_PAYLOAD_BYTES).then_some(payload);
    // NULL is a deliberately uncached group, not a negative commercial fact.
    // It is still read live and is reconsidered when the source changes.
    let bytes=if payload.is_some(){len as i64}else{0};
    tx.execute("INSERT INTO commercial_fact_cache(kind,entity_key,payload,payload_bytes) VALUES(?1,?2,?3,?4)",params![kind.name(),key,payload,bytes]).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(true)
}

pub(super) fn process_selected(db:&mut Connection)->Result<usize,String>{
    let mut count=0;
    for _ in 0..4 {
        if super::mail_sync::background_yield(){break;}
        let invoice=fill_one(db,Kind::Invoice)?;
        if invoice{count+=1;}
        if super::mail_sync::background_yield(){break;}
        let sales=fill_one(db,Kind::Sales)?;
        if sales{count+=1;}
        if !invoice&&!sales{break;}
    }
    Ok(count)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn sales_projection_invalidates_only_changed_source_and_survives_rollback(){
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute_batch("INSERT INTO sales_requests(id,status,customer_name,external_number) VALUES(1,'draft','A','A-1'),(2,'draft','B','B-1');").unwrap();
        assert!(fill_one(&mut db,Kind::Sales).unwrap());
        assert!(fill_one(&mut db,Kind::Sales).unwrap());
        assert!(!fill_one(&mut db,Kind::Sales).unwrap());
        assert_eq!(read_sales(&db).unwrap(),Kind::Sales.live(&db,None).unwrap());
        db.execute("UPDATE sales_requests SET external_number='A-2' WHERE id=1",[]).unwrap();
        assert_eq!(missing_keys(&db,Kind::Sales,10,true).unwrap(),vec!["1"]);
        assert_eq!(read_sales(&db).unwrap(),Kind::Sales.live(&db,None).unwrap());
        assert!(fill_one(&mut db,Kind::Sales).unwrap());
        {
            let tx=db.transaction().unwrap();
            tx.execute("UPDATE sales_requests SET external_number='ROLLBACK' WHERE id=1",[]).unwrap();
            assert_eq!(missing_keys(&tx,Kind::Sales,10,true).unwrap(),vec!["1"]);
            tx.rollback().unwrap();
        }
        assert!(missing_keys(&db,Kind::Sales,10,true).unwrap().is_empty());
        assert_eq!(read_sales(&db).unwrap(),Kind::Sales.live(&db,None).unwrap());
        db.execute("DELETE FROM sales_requests WHERE id=2",[]).unwrap();
        assert_eq!(read_sales(&db).unwrap().0.len(),1);
    }
}
