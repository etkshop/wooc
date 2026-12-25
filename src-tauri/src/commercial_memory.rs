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
    let condition=if worker {"c.entity_key IS NULL"}else{"c.payload IS NULL"};
    // Walk the native primary key/index rather than sorting stringified IDs.
    let sql=match kind {
        Kind::Sales=>format!("SELECT CAST(r.id AS TEXT) FROM sales_requests r LEFT JOIN commercial_fact_cache c ON c.kind=?1 AND c.entity_key=CAST(r.id AS TEXT) WHERE {condition} ORDER BY r.id LIMIT ?2"),
        Kind::Invoice=>format!("SELECT DISTINCT i.number FROM invoices i LEFT JOIN commercial_fact_cache c ON c.kind=?1 AND c.entity_key=i.number WHERE {condition} ORDER BY i.number LIMIT ?2"),
    };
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

fn fill_key(db:&mut Connection,kind:Kind,key:&str)->Result<bool,String>{
    // A deferred transaction keeps the read and eventual write atomic
    // without holding the writer lock during parsing. A concurrent change
    // may make SQLite reject the upgrade; the next pass safely retries.
    let tx=db.transaction_with_behavior(TransactionBehavior::Deferred).map_err(err)?;
    let already:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM commercial_fact_cache WHERE kind=?1 AND entity_key=?2)",params![kind.name(),key],|r|r.get(0)).map_err(err)?;
    if already{return Ok(false);}
    let exists:bool=match kind {
        Kind::Invoice=>tx.query_row("SELECT EXISTS(SELECT 1 FROM invoices WHERE number=?1)",[key],|r|r.get(0)),
        Kind::Sales=>tx.query_row("SELECT EXISTS(SELECT 1 FROM sales_requests WHERE id=?1)",[key.parse::<i64>().map_err(err)?],|r|r.get(0)),
    }.map_err(err)?;
    if !exists{return Ok(false);}
    let facts=kind.live(&tx,Some(key))?;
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

#[cfg(test)]
fn fill_one(db:&mut Connection,kind:Kind)->Result<bool,String>{
    let Some(key)=missing_keys(db,kind,1,true)?.into_iter().next() else{return Ok(false);};
    fill_key(db,kind,&key)
}

pub(super) fn process_selected(db:&mut Connection)->Result<usize,String>{
    if super::mail_sync::background_yield(){return Ok(0);}
    // Select a small batch once per kind. Do not repeatedly scan all keys
    // after each individual write; the fill transaction rechecks the key.
    let invoices=missing_keys(db,Kind::Invoice,4,true)?;
    let sales=missing_keys(db,Kind::Sales,4,true)?;
    let mut count=0;
    for (kind,keys) in [(Kind::Invoice,invoices),(Kind::Sales,sales)] {
        for key in keys {
            if super::mail_sync::background_yield(){return Ok(count);}
            if fill_key(db,kind,&key)?{count+=1;}
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn invoice_group_cache_matches_live_and_mail_flags_do_not_invalidate(){
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute_batch("INSERT INTO organizations(id,inn,name) VALUES(1,'0000000000','Supplier'),(2,'500100732259','Buyer'),(3,'7728168971','Other buyer');
            INSERT INTO own_organizations(organization_id) VALUES(1);
            INSERT INTO invoices(id,supplier_id,number) VALUES(1,1,'T-1'),(2,1,'T-2');
            INSERT INTO invoice_revisions(id,invoice_id,buyer_id,invoice_date,content_fingerprint,currency,total_minor,vat_minor) VALUES
              (1,1,2,'2026-01-02','a','RUB',10000,0),(2,1,3,'2026-01-03','b','RUB',20000,0),(3,2,2,'2026-01-04','c','RUB',30000,0);
            INSERT INTO invoice_items(revision_id,ordinal,code,name,quantity,unit,total_minor) VALUES(1,1,'A','Part A','1','шт',10000),(2,1,'B','Part B','1','шт',20000),(3,1,'C','Part C','1','шт',30000);").unwrap();
        let account=serde_json::json!(["imap.example.test",993,"sales@example.test"]).to_string();
        for (uid,msg) in [(1,"m1"),(2,"m2"),(3,"m3")]{
            db.execute("INSERT INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)",params![msg,account,format!("From: sales@example.test\r\nSubject: {msg}\r\n\r\nTest").into_bytes()]).unwrap();
            db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,'Sent',1,?2,?3)",params![account,uid,msg]).unwrap();
            db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'Sent',1,?2,?3,1700000000)",params![account,uid,serde_json::json!({"address":"sales@example.test","unread":true}).to_string()]).unwrap();
            db.execute("INSERT INTO attachments(id,message_id,part_path,filename,mime_type,content) VALUES(?1,?2,'1','fixture.pdf','application/pdf',x'00')",params![uid,msg]).unwrap();
            db.execute("INSERT INTO invoice_sources(revision_id,message_id,attachment_id) VALUES(?1,?2,?1)",params![uid,msg]).unwrap();
        }
        assert!(fill_one(&mut db,Kind::Invoice).unwrap());
        assert!(fill_one(&mut db,Kind::Invoice).unwrap());
        assert_eq!(read_invoices(&db).unwrap(),Kind::Invoice.live(&db,None).unwrap());
        db.execute("UPDATE headers SET payload=json_set(payload,'$.unread',0) WHERE uid=1",[]).unwrap();
        assert!(missing_keys(&db,Kind::Invoice,10,true).unwrap().is_empty());
        db.execute("UPDATE headers SET payload=json_set(payload,'$.address','buyer@example.test') WHERE uid=1",[]).unwrap();
        assert_eq!(missing_keys(&db,Kind::Invoice,10,true).unwrap(),vec!["T-1"]);
        assert_eq!(read_invoices(&db).unwrap(),Kind::Invoice.live(&db,None).unwrap());
        assert!(fill_one(&mut db,Kind::Invoice).unwrap());
        db.execute("UPDATE invoice_items SET name='Corrected part' WHERE revision_id=3",[]).unwrap();
        assert_eq!(missing_keys(&db,Kind::Invoice,10,true).unwrap(),vec!["T-2"]);
        assert_eq!(read_invoices(&db).unwrap(),Kind::Invoice.live(&db,None).unwrap());
    }

    #[test]
    fn saved_projection_is_reused_after_reopening_and_migration_is_idempotent(){
        let name=format!("barabachka-commercial-memory-{}-{}.sqlite3",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
        let path=std::env::temp_dir().join(name);
        {
            let mut db=super::super::open_cache(&path).unwrap();
            db.execute("INSERT INTO sales_requests(id,status,external_number) VALUES(1,'draft','A-1')",[]).unwrap();
            // Exercise the 32 -> 33 upgrade with an existing user row.
            db.execute_batch("PRAGMA user_version=32; DELETE FROM storage_migrations WHERE version=33;").unwrap();
            db=migrate(db).unwrap();
            assert!(fill_one(&mut db,Kind::Sales).unwrap());
        }
        {
            let db=super::super::open_cache(&path).unwrap();
            let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
            assert_eq!(version,SCHEMA_VERSION);
            assert!(missing_keys(&db,Kind::Sales,10,true).unwrap().is_empty());
            assert_eq!(read_sales(&db).unwrap(),Kind::Sales.live(&db,None).unwrap());
            assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=33",[],|r|r.get::<_,i64>(0)).unwrap(),1);
            assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        }
        let _=std::fs::remove_file(&path);
        let _=std::fs::remove_file(format!("{}-wal",path.display()));
        let _=std::fs::remove_file(format!("{}-shm",path.display()));
    }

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
