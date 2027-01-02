//! Rebuildable canonical commercial projection. The original CRM, invoice
//! and document rows remain authoritative; an invalidated cache is never read.
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::Value;

pub(super) const SCHEMA_VERSION: i64 = 39;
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
    if version<33 {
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
    if version<34 {
        install_projection_state(&tx)?;
        tx.execute_batch("INSERT OR IGNORE INTO storage_migrations(version) VALUES(34); PRAGMA user_version=34;").map_err(err)?;
    }
    if version<35 {
        super::payments::install(&tx)?;
        tx.execute_batch("INSERT OR IGNORE INTO storage_migrations(version) VALUES(35); PRAGMA user_version=35;").map_err(err)?;
    }
    if version<36 {
        super::payments::install_manual_links(&tx)?;
        tx.execute_batch("INSERT OR IGNORE INTO storage_migrations(version) VALUES(36); PRAGMA user_version=36;").map_err(err)?;
    }
    if version<37 {
        super::payments::install_corrections(&tx)?;
        tx.execute_batch("INSERT OR IGNORE INTO storage_migrations(version) VALUES(37); PRAGMA user_version=37;").map_err(err)?;
    }
    if version<38 {
        super::customer_memory::install(&tx)?;
        tx.execute_batch("INSERT OR IGNORE INTO storage_migrations(version) VALUES(38); PRAGMA user_version=38;").map_err(err)?;
    }
    if version<39 {
        // Raise the previous default once; preserve all other explicitly selected limits.
        tx.execute_batch("UPDATE settings SET payload='16384' WHERE key='ai-customer-summary-tokens' AND payload='4096'; INSERT OR IGNORE INTO storage_migrations(version) VALUES(39); PRAGMA user_version=39;").map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(db)
}

// Separate revision tokens: a manual control decision does not invalidate
// request/proposal associations. A random token also avoids reuse after a
// database restore followed by a different sequence of changes.
const LINK_LIMIT: usize = 2 * 1024 * 1024;

fn install_projection_state(db:&Connection)->Result<(),String>{
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS commercial_projection_state(
            kind TEXT PRIMARY KEY CHECK(kind IN ('control','links')),
            revision TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            saved_revision TEXT,
            payload TEXT
         ) WITHOUT ROWID;
         INSERT OR IGNORE INTO commercial_projection_state(kind) VALUES('control'),('links');"
    ).map_err(err)?;
    // Source tables, not derived cache writes. This deliberately invalidates
    // the whole relationship projection on relevant source changes: a new
    // competing request can invalidate a previously unambiguous relationship.
    let both="UPDATE commercial_projection_state SET revision=lower(hex(randomblob(16))) WHERE kind IN ('control','links');";
    let control="UPDATE commercial_projection_state SET revision=lower(hex(randomblob(16))) WHERE kind='control';";
    fn add(db:&Connection,table:&str,event:&str,when:&str,body:&str)->Result<(),String>{
        let name=format!("commercial_projection_{table}_{}",event.split_whitespace().next().unwrap_or("").to_ascii_lowercase());
        // AFTER skips ignored inserts (routine IMAP/CRM synchronization).
        db.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS {name} AFTER {event} ON {table} {when} BEGIN {body} END;")).map_err(err)
    }
    for table in ["invoices","invoice_revisions","invoice_items","invoice_sources","sales_requests","sales_request_items","sales_request_sources","sales_item_evidence","sales_manual_edits","document_classifications","document_extractions","document_blocks",
        "organizations","own_organizations","organization_messages","crm_local_organizations","crm_mail_org_quarantine","crm_message_org_quarantine","crm_organization_phones"] {
        for event in ["INSERT","UPDATE","DELETE"] {
            // Manager and display name are resolved live for analytics;
            // a client reassignment still needs a fresh control snapshot.
            let condition=if table=="organizations" && event=="UPDATE" {
                "WHEN OLD.id IS NOT NEW.id OR OLD.inn IS NOT NEW.inn OR OLD.name IS NOT NEW.name OR OLD.manager_id IS NOT NEW.manager_id OR OLD.archived_at IS NOT NEW.archived_at OR OLD.merged_into_id IS NOT NEW.merged_into_id OR OLD.source IS NOT NEW.source"
            }else{""};
            add(db,table,event,condition,both)?;
        }
    }
    // Ordinary AI reports are not inputs to these projections. Text demand
    // analysis affects them through its request row, and linked run edits.
    let relevant_run=|r:&str|format!("({r}.prompt_version='mail-followup-v1' OR EXISTS(SELECT 1 FROM sales_requests s WHERE s.analysis_run_id={r}.id))");
    for event in ["INSERT","UPDATE","DELETE"] {
        let condition=match event {
            "INSERT"=>relevant_run("NEW"),
            "UPDATE"=>format!("{} OR {}",relevant_run("OLD"),relevant_run("NEW")),
            _=>relevant_run("OLD"),
        };
        add(db,"analysis_runs",event,&format!("WHEN {condition}"),both)?;
    }
    for table in ["crm_managers","contacts","organization_contacts","crm_contact_emails","crm_contact_org_quarantine","crm_contact_org_exclusions","mail_thread_keys","attachments","documents","control_cases","control_link_decisions","sent_links","missing_mail_locations","mailbox_epochs"] {
        for event in ["INSERT","UPDATE","DELETE"] {add(db,table,event,"",control)?;}
    }
    // The local_headers view adds the current move phase and Sent link.
    // Retry counters alone should not rebuild the control snapshot.
    add(db,"move_jobs","INSERT","",control)?;
    add(db,"move_jobs","DELETE","",control)?;
    add(db,"move_jobs","UPDATE","WHEN OLD.mail_id IS NOT NEW.mail_id OR OLD.phase IS NOT NEW.phase",control)?;
    // A mail move or new reply affects control, even without a commercial
    // fact. For links, only envelopes referenced by facts matter.
    let linked=|r:&str|format!("EXISTS(SELECT 1 FROM mail_locations l WHERE l.account={r}.account AND l.folder={r}.folder AND l.validity={r}.validity AND l.uid={r}.uid AND (EXISTS(SELECT 1 FROM invoice_sources s WHERE s.message_id=l.message_id) OR EXISTS(SELECT 1 FROM sales_request_sources s WHERE s.message_id=l.message_id)))");
    let source=|r:&str|format!("(EXISTS(SELECT 1 FROM invoice_sources s WHERE s.message_id={r}.message_id) OR EXISTS(SELECT 1 FROM sales_request_sources s WHERE s.message_id={r}.message_id))");
    // REPLACE may remove an old location without firing its DELETE
    // trigger. Capture the old commercial source before replacement;
    // the normal AFTER INSERT handles the new location and control.
    db.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS commercial_projection_location_replace BEFORE INSERT ON mail_locations WHEN EXISTS(SELECT 1 FROM mail_locations l WHERE l.account=NEW.account AND l.folder=NEW.folder AND l.validity=NEW.validity AND l.uid=NEW.uid AND l.message_id IS NOT NEW.message_id) AND {} BEGIN UPDATE commercial_projection_state SET revision=lower(hex(randomblob(16))) WHERE kind='links'; END;",linked("NEW"))).map_err(err)?;
    for event in ["INSERT","UPDATE","DELETE"] {
        let condition=match event {
            "INSERT"=>format!("{} OR {}",source("NEW"),linked("NEW")),
            "UPDATE"=>format!("{} OR {} OR {} OR {}",source("OLD"),source("NEW"),linked("OLD"),linked("NEW")),
            _=>source("OLD"),
        };
        let body=format!("{control} UPDATE commercial_projection_state SET revision=lower(hex(randomblob(16))) WHERE kind='links' AND ({condition});");
        let when=match event {
            "UPDATE"=>"WHEN OLD.message_id IS NOT NEW.message_id OR OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid",
            _=>"",
        };
        add(db,"mail_locations",event,when,&body)?;
        let condition=match event {"INSERT"=>linked("NEW"),"UPDATE"=>format!("{} OR {}",linked("OLD"),linked("NEW")),_=>linked("OLD")};
        let body=format!("{control} UPDATE commercial_projection_state SET revision=lower(hex(randomblob(16))) WHERE kind='links' AND ({condition});");
        // Header fields used by matching/priority/navigation. Read/starred
        // changes alone do not alter this evidence.
        let header_when=if event=="UPDATE" {
            "WHEN OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid OR OLD.date_utc IS NOT NEW.date_utc OR CASE WHEN json_valid(OLD.payload) AND json_valid(NEW.payload) THEN json_remove(OLD.payload,'$.unread','$.read','$.seen','$.flagged','$.starred','$.isRead','$.isStarred','$.flags') IS NOT json_remove(NEW.payload,'$.unread','$.read','$.seen','$.flagged','$.starred','$.isRead','$.isStarred','$.flags') ELSE OLD.payload IS NOT NEW.payload END"
        }else{""};
        add(db,"headers",event,header_when,&body)?;
        let local_when=if event=="UPDATE" {
            "WHEN OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account OR OLD.folder IS NOT NEW.folder OR OLD.validity IS NOT NEW.validity OR OLD.uid IS NOT NEW.uid OR OLD.date_utc IS NOT NEW.date_utc OR OLD.local_folder IS NOT NEW.local_folder"
        }else{""};
        add(db,"local_mail",event,local_when,&body)?;
    }
    add(db,"mail_messages","UPDATE OF id,account","WHEN OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account",both)?;
    add(db,"mail_messages","INSERT","",control)?;
    add(db,"mail_messages","DELETE","",control)?;
    // Only confirmed SMTP outcomes affect control. Changes to retry
    // scheduling, error descriptions or APPEND bookkeeping need not rebuild.
    add(db,"outgoing_operations","INSERT","WHEN NEW.status IN ('accepted','append_pending','synced')",control)?;
    add(db,"outgoing_operations","DELETE","WHEN OLD.status IN ('accepted','append_pending','synced')",control)?;
    add(db,"outgoing_operations","UPDATE OF status,account_key,created_at","WHEN (OLD.status IN ('accepted','append_pending','synced')) IS NOT (NEW.status IN ('accepted','append_pending','synced')) OR ((NEW.status IN ('accepted','append_pending','synced')) AND (OLD.account_key IS NOT NEW.account_key OR OLD.created_at IS NOT NEW.created_at))",control)?;
    // Keep the large raw BLOB out of ordinary status-only APPEND updates.
    db.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS commercial_projection_outgoing_raw AFTER UPDATE OF raw ON outgoing_operations WHEN NEW.status IN ('accepted','append_pending','synced') BEGIN {control} END;")).map_err(err)?;
    Ok(())
}

pub(super) fn control_revision(db:&Connection)->Result<String,String>{
    db.query_row("SELECT revision FROM commercial_projection_state WHERE kind='control'",[],|r|r.get(0)).map_err(err)
}

pub(super) fn saved_proposal_links(db:&Connection)->Result<Option<Vec<Value>>,String>{
    let raw:Option<String>=db.query_row("SELECT CASE WHEN saved_revision=revision THEN payload END FROM commercial_projection_state WHERE kind='links'",[],|r|r.get(0)).map_err(err)?;
    Ok(raw.and_then(|s|serde_json::from_str(&s).ok()))
}

pub(super) fn proposal_refresh_needed(db:&Connection)->Result<bool,String>{
    db.query_row("SELECT saved_revision IS NOT revision FROM commercial_projection_state WHERE kind='links'",[],|r|r.get(0)).map_err(err)
}

// Caller holds the same SQLite transaction that produced the links. A
// concurrent writer cannot publish results for a different source snapshot.
pub(super) fn save_proposal_links(db:&Connection,links:&[Value])->Result<(),String>{
    let raw=serde_json::to_string(links).map_err(err)?;
    let payload=(raw.len()<=LINK_LIMIT).then_some(raw);
    // Oversized results are still computed live; remember the attempt so
    // the idle worker does not repeatedly rebuild the same oversized set.
    db.execute("UPDATE commercial_projection_state SET saved_revision=revision,payload=?1 WHERE kind='links'",[payload]).map_err(err)?;
    Ok(())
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
    fn projection_revisions_preserve_links_on_manual_control_changes_and_rollback(){
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        save_proposal_links(&db,&[]).unwrap();
        let initial=control_revision(&db).unwrap();
        assert_eq!(saved_proposal_links(&db).unwrap(),Some(vec![]));
        db.execute("INSERT INTO control_cases(case_key,status,event_fingerprint,updated_at) VALUES('test','done','f',1)",[]).unwrap();
        assert_ne!(control_revision(&db).unwrap(),initial);
        assert!(!proposal_refresh_needed(&db).unwrap());
        {
            let tx=db.transaction().unwrap();
            tx.execute("INSERT INTO sales_requests(status) VALUES('draft')",[]).unwrap();
            assert!(proposal_refresh_needed(&tx).unwrap());
            assert!(saved_proposal_links(&tx).unwrap().is_none());
            tx.rollback().unwrap();
        }
        assert_eq!(saved_proposal_links(&db).unwrap(),Some(vec![]));
        db.execute("INSERT INTO sales_requests(status) VALUES('draft')",[]).unwrap();
        assert!(proposal_refresh_needed(&db).unwrap());
        assert!(saved_proposal_links(&db).unwrap().is_none());
    }

    #[test]
    fn projection_ignores_read_flags_and_unconfirmed_smtp(){
        let db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{\"subject\":\"Test\",\"unread\":true}',1)",[]).unwrap();
        let revision=control_revision(&db).unwrap();
        db.execute("INSERT OR IGNORE INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{}',1)",[]).unwrap();
        assert_eq!(control_revision(&db).unwrap(),revision);
        db.execute("UPDATE headers SET payload=json_set(payload,'$.unread',0) WHERE uid=1",[]).unwrap();
        assert_eq!(control_revision(&db).unwrap(),revision);
        db.execute("INSERT INTO outgoing_operations(operation_id,account_key,raw,status,created_at) VALUES('o','smtp:a',x'00','uncertain',2)",[]).unwrap();
        assert_eq!(control_revision(&db).unwrap(),revision);
        db.execute("UPDATE outgoing_operations SET status='accepted' WHERE operation_id='o'",[]).unwrap();
        let accepted=control_revision(&db).unwrap();
        assert_ne!(accepted,revision);
        db.execute("UPDATE outgoing_operations SET status='append_pending' WHERE operation_id='o'",[]).unwrap();
        assert_eq!(control_revision(&db).unwrap(),accepted);
    }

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
            save_proposal_links(&db,&[]).unwrap();
            // The previous released schema upgrades without dropping
            // canonical facts, source rows or saved manual decisions.
            db.execute_batch("PRAGMA user_version=33; DELETE FROM storage_migrations WHERE version=34;").unwrap();
            db=migrate(db).unwrap();
        }
        {
            let db=super::super::open_cache(&path).unwrap();
            let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
            assert_eq!(version,SCHEMA_VERSION);
            assert_eq!(saved_proposal_links(&db).unwrap(),Some(vec![]));
            assert_eq!(db.query_row("SELECT count(*) FROM storage_migrations WHERE version=34",[],|r|r.get::<_,i64>(0)).unwrap(),1);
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
