//! Synthetic SQLite benchmark for Stage 3.10. Run with:
//! cargo test --lib --locked perf_bench -- --ignored --nocapture
use super::*;
use rusqlite::{params, Connection};
use std::time::Instant;

fn account_key() -> String {
    serde_json::json!(["imap.example.test", 993, "user@example.test"]).to_string()
}

fn make_payload(id: i64, thread: bool) -> String {
    let message_id = if thread {
        format!("<thread-{id}@example.test>")
    } else {
        format!("<msg-{id}@example.test>")
    };
    serde_json::json!({
        "local_id": id,
        "revision": 1,
        "local_folder": "INBOX",
        "sync_status": null,
        "outgoing_id": null,
        "trace_id": null,
        "origin": null,
        "to": ["recipient@example.test"],
        "cc": [],
        "reply_to": [],
        "thread_metadata_indexed": true,
        "thread_metadata_version": 3,
        "references": if thread { "<root@example.test>" } else { "" },
        "message_id": message_id,
        "in_reply_to": "",
        "preview": "Синтетическое письмо для измерения производительности.",
        "account": account_key(),
        "key": format!("1:{id}"),
        "sender": "ООО Тестовый Отправитель",
        "address": "sender@example.test",
        "subject": format!("Синтетическое письмо {id}"),
        "date": "12 Dec 2026 10:00:00 +0000",
        "unread": id % 7 == 0,
        "answered": false,
        "starred": false,
        "folder": "INBOX",
        "uid": id,
        "validity": 1
    })
    .to_string()
}

fn seed_db(path: &std::path::Path, total: i64) {
    let mut db = open_cache(path).unwrap();
    db.execute_batch("PRAGMA synchronous=OFF;").unwrap();
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let account = account_key();
    let filler = "Текст письма для фонового поиска и отображения. ".repeat(35);
    let long_plain = format!(
        "{}\n\nС уважением,\nООО Тестовый Отправитель\n-- \n> Цитата предыдущей переписки\n{}",
        filler.repeat(4),
        "> Цитируемый текст ответа. ".repeat(80)
    );
    let long_html = format!(
        "<html><body><div><p>{}</p><blockquote>{}</blockquote></div></body></html>",
        filler.repeat(4),
        "Цитируемый HTML. ".repeat(200)
    );
    let thread_from = total - 99;
    {
        let mut insert_header = tx
            .prepare("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES(?1,'INBOX',1,?2,?3,?4)")
            .unwrap();
        let mut insert_body = tx
            .prepare("INSERT INTO bodies(account,folder,validity,uid,payload) VALUES(?1,'INBOX',1,?2,?3)")
            .unwrap();
        let mut insert_segments = tx
            .prepare("INSERT INTO mail_body_segments(account,folder,validity,uid,parser_version,payload) VALUES(?1,'INBOX',1,?2,3,?3)")
            .unwrap();
        let mut insert_part = tx
            .prepare("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,disposition,transfer_encoding,charset,encoded_size,is_attachment) VALUES(?1,'INBOX',1,?2,'2','application/pdf','invoice.pdf','attachment','base64',NULL,250000,1)")
            .unwrap();
        for id in 1..=total {
            let long = id > total - 300 || (thread_from..=total).contains(&id);
            let text = if long { long_plain.clone() } else { filler.clone() };
            let html: Option<String> = if long { Some(long_html.clone()) } else { None };
            let in_thread = (thread_from..=total).contains(&id);
            let mut payload = make_payload(id, in_thread);
            if in_thread {
                let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
                let mut obj = value.as_object().unwrap().clone();
                obj.insert(
                    "in_reply_to".into(),
                    serde_json::Value::String("<root@example.test>".into()),
                );
                obj.insert("preview".into(), serde_json::Value::String(String::new()));
                payload = serde_json::Value::Object(obj).to_string();
            }
            insert_header
                .execute(params![account, id, payload, id * 60])
                .unwrap();
            let body = MailBody { text, html };
            insert_body
                .execute(params![account, id, serde_json::to_string(&body).unwrap()])
                .unwrap();
            let segments = serde_json::to_string(&split_mail_text(&body.text)).unwrap();
            if !in_thread && id <= total - 100 {
                insert_segments
                    .execute(params![account, id, segments])
                    .unwrap();
            }
            if id % 10 == 0 || in_thread {
                insert_part.execute(params![account, id]).unwrap();
            }
            if in_thread {
                tx.execute(
                    "INSERT OR IGNORE INTO mail_thread_keys(account,folder,validity,uid,thread_key) VALUES(?1,'INBOX',1,?2,'root@example.test')",
                    params![account, id],
                )
                .unwrap();
            }
        }
    }
    tx.commit().unwrap();
    let count: i64 = db
        .query_row("SELECT count(*) FROM local_headers", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, total);
}

fn legacy_segments(db: &Connection, account: &str, uid: i64) -> Vec<MailSegment> {
    use rusqlite::OptionalExtension;
    let cached: Option<String> = db
        .query_row(
            "SELECT payload FROM mail_body_segments WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=?2 AND parser_version=3",
            params![account, uid],
            |r| r.get(0),
        )
        .optional()
        .unwrap();
    if let Some(payload) = cached {
        return serde_json::from_str(&payload).unwrap();
    }
    let raw: String = db
        .query_row(
            "SELECT payload FROM bodies WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=?2",
            params![account, uid],
            |r| r.get(0),
        )
        .unwrap();
    let body: MailBody = serde_json::from_str(&raw).unwrap();
    split_mail_text(&body.text)
}

fn legacy_attachments(db: &Connection, account: &str, uid: i64) -> usize {
    let mut stmt = db
        .prepare("SELECT section FROM remote_mime_parts WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=?2 AND is_attachment=1 ORDER BY section")
        .unwrap();
    let rows = stmt
        .query_map(params![account, uid], |r| r.get::<_, String>(0))
        .unwrap();
    rows.count()
}

fn legacy_thread(db: &Connection, account: &str, seed_uid: i64) -> usize {
    let payload: String = db
        .query_row(
            "SELECT payload FROM local_headers WHERE account=?1 AND folder='INBOX' AND validity=1 AND uid=?2",
            params![account, seed_uid],
            |r| r.get(0),
        )
        .unwrap();
    let seed: Incoming = serde_json::from_str(&payload).unwrap();
    let mut queue = vec![seed];
    let mut visited = HashSet::new();
    let mut stmt = db
        .prepare("SELECT h.payload FROM mail_thread_keys k JOIN local_headers h USING(account,folder,validity,uid) WHERE k.account=?1 AND k.thread_key=?2 ORDER BY h.folder,h.validity,h.uid")
        .unwrap();
    let mut cursor = 0;
    while cursor < queue.len() {
        for id in incoming_thread_ids(&queue[cursor]) {
            if !visited.insert(id.clone()) {
                continue;
            }
            let rows = stmt
                .query_map(params![account, id], |r| r.get::<_, String>(0))
                .unwrap();
            for row in rows {
                let item: Incoming = serde_json::from_str(&row.unwrap()).unwrap();
                if !queue.iter().any(|q| q.folder == item.folder && q.validity == item.validity && q.uid == item.uid) {
                    queue.push(item);
                }
            }
        }
        cursor += 1;
    }
    for item in &mut queue {
        use rusqlite::OptionalExtension;
        let body: Option<String> = db
            .query_row(
                "SELECT payload FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
                params![account, item.folder, item.validity, item.uid],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        if let Some(body) = body.and_then(|raw| serde_json::from_str::<MailBody>(&raw).ok()) {
            item.preview = mail_preview(&body.text);
        }
    }
    queue.len()
}

#[test]
#[ignore]
fn perf_bench_stage310() {
    let path = std::env::temp_dir().join(format!(
        "barabachka-perf310-{}-{}.sqlite3",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let setup = Instant::now();
    seed_db(&path, 20_000);
    let setup_ms = setup.elapsed().as_secs_f64() * 1000.0;
    let db = open_cache(&path).unwrap();
    let account = account_key();
    let total = 20_000i64;
    println!("BENCH setup_20k_ms={setup_ms:.1}");

    // Same deterministic 20k UID set, identical output, old full sort vs bounded selection.
    let pending:Vec<u32>=(0..20_000).map(|i|(i*7919)%20_000+1).collect();
    let recent=HashSet::new();
    let mut full_sort_us=Vec::new();
    let mut bounded_us=Vec::new();
    for _ in 0..50 {
        let mut old=pending.clone();
        let start=Instant::now();
        old.sort_unstable_by_key(|uid|(!recent.contains(uid),std::cmp::Reverse(*uid)));
        old.truncate(3);
        full_sort_us.push(start.elapsed().as_secs_f64()*1_000_000.0);
        let mut new=pending.clone();
        let start=Instant::now();
        select_archive_batch(&mut new,&recent);
        bounded_us.push(start.elapsed().as_secs_f64()*1_000_000.0);
        assert_eq!(old,new);
        std::hint::black_box(new);
    }
    full_sort_us.sort_by(f64::total_cmp);
    bounded_us.sort_by(f64::total_cmp);
    println!("BENCH archive_batch_20k_full_sort_p50_us={:.2} bounded_p50_us={:.2}",full_sort_us[25],bounded_us[25]);

    // Individual cold connection reads; report percentiles, not just batch averages.
    let mut opens_ms=Vec::new();
    for uid in (total-199)..=total {
        let start=Instant::now();
        let hydrated=hydrate_mail_at(&path,&account,"INBOX",1,uid as u32).unwrap();
        assert!(hydrated.body_cached);
        assert!(!hydrated.attachment_error);
        std::hint::black_box(serde_json::to_string(&hydrated).unwrap());
        opens_ms.push(start.elapsed().as_secs_f64()*1000.0);
    }
    opens_ms.sort_by(f64::total_cmp);
    println!("BENCH cached_open_20k_samples={} p50_ms={:.3} p95_ms={:.3} max_ms={:.3}",opens_ms.len(),opens_ms[99],opens_ms[189],opens_ms[199]);


    for size in [10usize, 30, 100] {
        let start_uid = total - size as i64 + 1;
        let iterations = if size == 100 { 5 } else { 20 };
        let mut legacy_ns = Vec::new();
        let mut new_ns = Vec::new();
        let mut thread_ns = Vec::new();
        let mut new_thread_ns = Vec::new();
        let mut body_only_ns = Vec::new();
        for _ in 0..iterations {
            let start = Instant::now();
            for uid in start_uid..=total {
                let body = cached_body(&path, &account, "INBOX", 1, uid as u32)
                    .unwrap()
                    .unwrap();
                let _ = serde_json::from_str::<MailBody>(
                    &serde_json::to_string(&body).unwrap(),
                )
                .unwrap();
                let segments = legacy_segments(&db, &account, uid);
                let attachments = legacy_attachments(&db, &account, uid);
                std::hint::black_box((body.text.len(), segments.len(), attachments));
            }
            legacy_ns.push(start.elapsed().as_nanos() as f64 / size as f64);
            let start = Instant::now();
            for uid in start_uid..=total {
                let hydrated = hydrate_mail_at(&path, &account, "INBOX", 1, uid as u32).unwrap();
                let serialized = serde_json::to_string(&hydrated).unwrap();
                std::hint::black_box(serialized.len());
            }
            new_ns.push(start.elapsed().as_nanos() as f64 / size as f64);
            let start = Instant::now();
            for uid in start_uid..=total {
                let body = cached_body(&path, &account, "INBOX", 1, uid as u32)
                    .unwrap()
                    .unwrap();
                std::hint::black_box(body.text.len());
            }
            body_only_ns.push(start.elapsed().as_nanos() as f64 / size as f64);
        }
        for _ in 0..5 {
            let start = Instant::now();
            let len = legacy_thread(&db, &account, total);
            std::hint::black_box(len);
            thread_ns.push(start.elapsed().as_secs_f64() * 1000.0);
            let start = Instant::now();
            let len = cached_mail_thread_at(&path, &account, "INBOX", 1, total as u32)
                .unwrap()
                .len();
            std::hint::black_box(len);
            new_thread_ns.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        legacy_ns.sort_by(f64::total_cmp);
        new_ns.sort_by(f64::total_cmp);
        body_only_ns.sort_by(f64::total_cmp);
        thread_ns.sort_by(f64::total_cmp);
        new_thread_ns.sort_by(f64::total_cmp);
        let median = |v: &[f64]| v[v.len() / 2];
        println!(
            "BENCH legacy_load thread={size} avg_per_message_us={:.1} body_only_us={:.1} thread_refresh_ms={:.2}",
            median(&legacy_ns) / 1000.0,
            median(&body_only_ns) / 1000.0,
            median(&thread_ns)
        );
        println!(
            "BENCH hydrate_load thread={size} avg_per_message_us={:.1} thread_refresh_ms={:.2}",
            median(&new_ns) / 1000.0,
            median(&new_thread_ns)
        );
    }
    let start = Instant::now();
    let rows: Vec<String> = {
        let mut stmt = db
            .prepare("SELECT payload,date_utc,id FROM local_headers WHERE account=?1 AND local_folder='INBOX' AND (?2 IS NULL OR (date_utc,id)<(?2,?3)) ORDER BY date_utc DESC,id DESC LIMIT ?4")
            .unwrap();
        let rows = stmt
            .query_map(params![account, Option::<i64>::None, Option::<i64>::None, 100], |r| {
                r.get::<_, String>(0)
            })
            .unwrap();
        rows.collect::<Result<Vec<_>, _>>().unwrap()
    };
    let page_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let parsed = rows
        .iter()
        .filter_map(|raw| serde_json::from_str::<Incoming>(raw).ok())
        .count();
    let parse_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("BENCH list_page_100_query_ms={page_ms:.2} parse_ms={parse_ms:.2} parsed={parsed}");

    let start = Instant::now();
    let matches: i64 = db
        .query_row(
            "SELECT count(*) FROM mail_search WHERE mail_search MATCH ?1",
            ["фонового"],
            |r| r.get(0),
        )
        .unwrap_or(-1);
    println!(
        "BENCH fts_query_ms={:.2} matches={matches}",
        start.elapsed().as_secs_f64() * 1000.0
    );
    let start = Instant::now();
    let hits: Vec<(String, u32, u32)> = {
        let mut stmt = db
            .prepare("SELECT account,folder,validity,uid FROM mail_search WHERE mail_search MATCH ?1 LIMIT 100")
            .unwrap();
        let rows = stmt
            .query_map(["фонового"], |r| Ok((r.get(0)?, r.get(2)?, r.get(3)?)))
            .unwrap();
        rows.collect::<Result<Vec<_>, _>>().unwrap()
    };
    println!(
        "BENCH fts_limit100_ms={:.2} hits={}",
        start.elapsed().as_secs_f64() * 1000.0,
        hits.len()
    );
    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
}


#[test]
#[ignore]
fn perf_bench_crm_20k() {
    let path = std::env::temp_dir().join(format!(
        "barabachka-perfcrm-{}-{}.sqlite3",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let setup = Instant::now();
    seed_db(&path, 20_000);
    let setup_ms = setup.elapsed().as_secs_f64() * 1000.0;
    let mut db = open_cache(&path).unwrap();
    let org = crate::crm::entities::save_organization(&mut db, None, crate::crm::entities::OrganizationInput {
        inn: "7707083893".into(), name: Some("ООО Тестовый Отправитель".into()),
        phones: Some(vec!["+7 (495) 111-22-33".into()]),
        domains: Some(vec!["example.test".into()]), ..Default::default()
    }).unwrap();
    crate::crm::entities::save_contact(&mut db, None, crate::crm::entities::ContactInput {
        emails: Some(vec!["sender@example.test".into()]), first_name: Some("Иван".into()),
        last_name: Some("Отправитель".into()), organization_ids: Some(vec![org.id]), ..Default::default()
    }).unwrap();
    println!("BENCH crm_setup_20k_ms={setup_ms:.1}");

    let start = Instant::now();
    let mut total_headers = 0usize;
    let mut total_messages = 0usize;
    let mut batches = 0usize;
    loop {
        let stats = crate::crm::process_batch(&mut db, 200, 200, 200).unwrap();
        total_headers += stats.headers;
        total_messages += stats.messages;
        batches += 1;
        if batches % 10 == 0 {
            eprintln!("PROGRESS batch={batches} headers={total_headers} assignments={} elapsed_ms={:.0}", stats.assignments, start.elapsed().as_secs_f64() * 1000.0);
        }
        if stats.headers == 0 && stats.messages == 0 && stats.assignments == 0 {
            break;
        }
        if batches > 500 { break; }
    }
    let extraction_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("BENCH crm_extract_20k_ms={extraction_ms:.1} headers={total_headers} messages={total_messages} batches={batches} per_header_us={:.1}", extraction_ms * 1000.0 / total_headers.max(1) as f64);
    let linked: i64 = db.query_row("SELECT count(*) FROM crm_local_organizations", [], |r| r.get(0)).unwrap();
    let proposals: i64 = db.query_row("SELECT count(*) FROM crm_extract_proposals", [], |r| r.get(0)).unwrap();
    println!("BENCH crm_links={linked} proposals={proposals}");

    eprintln!("PROGRESS extraction_done");
    for (label, query) in [("name", "Тестовый"), ("inn", "7707083893"), ("email", "sender@example.test"), ("phone", "+7 (495) 111-22-33")] {
        let start = Instant::now();
        let (orgs, contacts) = crate::search::crm_search_hits(&db, query, 8).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        println!("BENCH crm_search_{label}_ms={ms:.2} orgs={} contacts={}", orgs.len(), contacts.len());
    }
    eprintln!("PROGRESS search_done");
    let start = Instant::now();
    let suggestions = crate::search::recipient_suggestions(&db, "тестов", 12).unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("BENCH crm_autocomplete_ms={ms:.2} suggestions={}", suggestions.len());
    // Seed a bounded duplicate cluster to exercise duplicate detection.
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).unwrap();
    for i in 0..50i64 {
        let base = format!("770708{:03}", i);
        let w = [2, 4, 10, 3, 5, 9, 4, 6, 8];
        let sum: i64 = base.chars().zip(w).map(|(c, x)| c.to_digit(10).unwrap() as i64 * x).sum();
        let inn = format!("{}{}", base, (sum % 11) % 10);
        tx.execute("INSERT INTO organizations(inn,name,source,created_at,updated_at) VALUES(?1,'ООО Дубль','manual',unixepoch(),unixepoch())", [&inn]).unwrap();
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO crm_organization_phones(organization_id,phone,normalized) VALUES(?1,'+7 (495) 111-22-33','74951112233')", [id]).unwrap();
    }
    tx.commit().unwrap();
    let start = Instant::now();
    let org_dups = crate::crm::merge::org_duplicates(&db).unwrap();
    let contact_dups = crate::crm::merge::contact_duplicates(&db).unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("BENCH crm_duplicates_ms={ms:.2} org_pairs={} contact_pairs={}", org_dups.len(), contact_dups.len());

    let start = Instant::now();
    let status = crate::crm::extraction_status(&db).unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("BENCH crm_status_ms={ms:.2} done_local={} pending_local={} pending_proposals={}", status.done_local, status.pending_local, status.pending_proposals_contacts + status.pending_proposals_organizations);
    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
}
