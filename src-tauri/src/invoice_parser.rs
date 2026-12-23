//! Narrow parser for the 1C invoice print form. Input must preserve column gaps.
#[derive(Debug, PartialEq)]
pub(super) struct Item {
    pub code: String, pub name: String, pub quantity: String, pub unit: String,
    pub price: i64, pub vat_rate: String, pub vat: i64, pub total: i64,
}
#[derive(Debug, PartialEq)]
pub(super) struct Invoice {
    pub number: String, pub date: String, pub buyer: String,
    pub supplier: Option<String>, pub buyer_kpp: Option<String>, pub supplier_kpp: Option<String>,
    pub currency: Option<String>,
    pub total: i64, pub vat: i64, pub items: Vec<Item>,
}

fn labeled_inn(block: &str) -> Option<String> {
    block.match_indices("ИНН").find_map(|(pos, _)| {
        let digits = block[pos + "ИНН".len()..].trim_start_matches(|c: char| c.is_whitespace() || c == ':').split(|c: char| !c.is_ascii_digit()).next()?;
        crate::inn::is_valid_inn(digits).then(|| digits.to_string())
    })
}
fn labeled_kpp(block: &str) -> Option<String> {
    block.match_indices("КПП").find_map(|(pos, _)| {
        let digits: String = block[pos + "КПП".len()..].trim_start_matches(|c: char| c.is_whitespace() || c == ':').chars().take_while(|c| c.is_ascii_digit()).collect();
        (digits.len() == 9 && crate::crm::is_valid_kpp(&digits)).then_some(digits)
    })
}
fn money(s: &str) -> Option<i64> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let (a,b) = clean.split_once(',')?;
    if a.is_empty() || b.len()!=2 || !a.bytes().chain(b.bytes()).all(|c|c.is_ascii_digit()) { return None; }
    a.parse::<i64>().ok()?.checked_mul(100)?.checked_add(b.parse().ok()?)
}
fn columns(s: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut field = String::new();
    let mut gap = 0;
    for c in s.trim().chars() {
        if c.is_whitespace() { gap += 1; continue; }
        if gap >= 2 && !field.is_empty() { result.push(std::mem::take(&mut field)); }
        else if gap == 1 && !field.is_empty() { field.push(' '); }
        gap = 0;
        field.push(c);
    }
    if !field.is_empty() { result.push(field); }
    result
}
pub(super) fn parse(text: &str) -> Option<Invoice> {
    let (_, body) = text.split_once("Счет на оплату №")?;
    let (number, date) = body.lines().next()?.trim().split_once(" от ")?;
    let d: Vec<_> = date.split_whitespace().collect();
    if d.len()!=4 || d[3]!="г." { return None; }
    let month = ["января","февраля","марта","апреля","мая","июня","июля","августа","сентября","октября","ноября","декабря"].iter().position(|m| *m==d[1])?+1;
    let day:u32=d[0].parse().ok()?;
    let year:u32=d[2].parse().ok()?;
    if !(1..=31).contains(&day) || !(1900..=9999).contains(&year) || number.is_empty() { return None; }
    let header=body.split("Товары (работы, услуги)").next()?;
    let buyer_block=header.split_once("Покупатель")?.1;
    let buyer=labeled_inn(buyer_block)?;
    let supplier_block=header.split_once("Поставщик")?.1;
    let supplier_block=supplier_block.split("Покупатель").next().unwrap_or(supplier_block);
    let supplier=labeled_inn(supplier_block);
    if supplier.as_deref() == Some(buyer.as_str()) { return None; }
    let buyer_kpp=labeled_kpp(buyer_block);
    let supplier_kpp=labeled_kpp(supplier_block);
    let mut items=Vec::new();
    let mut prefix=String::new();
    let mut in_table=false;
    let mut total=None;
    let mut vat=None;
    let mut count=None;
    let mut currency=None;
    for line in body.lines() {
        let t=line.trim();
        if t.contains("Товары (работы, услуги)") { in_table=true; continue; }
        if let Some(s)=t.strip_prefix("Итого с НДС:") { total=money(s); }
        if t.starts_with("В т.ч. НДС") { vat=money(t.split_once(':')?.1); }
        if let Some(s)=t.strip_prefix("Всего наименований ") {
            count=s.split_once(',')?.0.parse::<usize>().ok();
            currency=s.split_whitespace().last().filter(|token| token.len()==3 && token.chars().all(|c| c.is_ascii_alphabetic())).map(|token| token.to_ascii_uppercase());
        }
        if t.starts_with("Итого:") { in_table=false; }
        if !in_table || t.is_empty() || t=="НДС" || t=="Ставка" { continue; }
        let cols=columns(line);
        let first=cols.first()?;
        let mut head=first.split_whitespace();
        if let Some(n)=head.next().and_then(|s|s.parse::<usize>().ok()) {
            let code=head.next()?;
            if head.next().is_some() || n!=items.len()+1 || cols.len()<8 { return None; }
            let name=if prefix.is_empty(){cols[1].clone()}else{format!("{} {}",std::mem::take(&mut prefix),cols[1])};
            if !cols[5].ends_with('%') { return None; }
            items.push(Item{code:code.into(),name,quantity:cols[2].clone(),unit:cols[3].clone(),price:money(&cols[4])?,vat_rate:cols[5].clone(),vat:money(&cols[6])?,total:money(&cols[7])?});
        } else {
            if cols.len()!=1 { return None; }
            if !prefix.is_empty(){prefix.push(' ');}
            prefix.push_str(t);
        }
    }
    let total=total?;
    let vat=vat?;
    if items.is_empty() || !prefix.is_empty() || count?!=items.len() || items.iter().try_fold(0i64,|a,i|a.checked_add(i.total))?!=total || items.iter().try_fold(0i64,|a,i|a.checked_add(i.vat))?!=vat { return None; }
    Some(Invoice{number:number.into(),date:format!("{year:04}-{month:02}-{day:02}"),buyer,supplier,buyer_kpp,supplier_kpp,currency,total,vat,items})
}
// Persist outgoing invoices in a single internal catalog namespace.
pub(super) fn save(db: &rusqlite::Connection, extraction: i64, invoice: &Invoice) -> rusqlite::Result<()> {
    use rusqlite::params;
    // Internal namespace for the existing single-supplier schema; no real supplier identity.
    db.execute("INSERT OR IGNORE INTO organizations(inn,name) VALUES('0000000000','Внутренний справочник')",[])?;
    let supplier:i64=db.query_row("SELECT id FROM organizations WHERE inn='0000000000'",[],|r|r.get(0))?;
    db.execute("INSERT OR IGNORE INTO own_organizations VALUES(?1)",[supplier])?;
    let (attachment,message):(i64,String)=db.query_row("SELECT a.id,a.message_id FROM document_extractions e JOIN documents d ON d.id=e.document_id JOIN attachments a ON a.id=d.attachment_id WHERE e.id=?1",[extraction],|r|Ok((r.get(0)?,r.get(1)?)))?;
    db.execute("INSERT OR IGNORE INTO organizations(inn) VALUES(?1)",[&invoice.buyer])?;
    let buyer:i64=db.query_row("SELECT id FROM organizations WHERE inn=?1",[&invoice.buyer],|r|r.get(0))?;
    db.execute("INSERT OR IGNORE INTO organization_messages VALUES(?1,?2)",params![buyer,message])?;
    use mailparse::MailHeaderMap;
    let raw:Vec<u8>=db.query_row("SELECT raw FROM mail_messages WHERE id=?1",[&message],|r|r.get(0))?;
    if let Ok(mail)=mailparse::parse_mail(&raw){
        let recipients=super::parse_participant_addresses(&mail.headers.get_first_value("To").unwrap_or_default());
        if recipients.len()==1 {
            let email=recipients[0].trim().to_lowercase();
            db.execute("INSERT OR IGNORE INTO contacts(email) VALUES(?1)",[&email])?;
            db.execute("INSERT OR IGNORE INTO organization_contacts SELECT ?1,id FROM contacts WHERE email=?2 AND NOT EXISTS(SELECT 1 FROM organization_contacts WHERE contact_id=contacts.id AND organization_id<>?1)",params![buyer,email])?;
        }
    }
    db.execute("INSERT OR IGNORE INTO invoices(supplier_id,number) VALUES(?1,?2)",params![supplier,invoice.number])?;
    let id:i64=db.query_row("SELECT id FROM invoices WHERE supplier_id=?1 AND number=?2",params![supplier,invoice.number],|r|r.get(0))?;
    // Canonical structured content, not filename or message identity, defines a revision.
    let fingerprint=serde_json::json!([invoice.date,invoice.buyer,invoice.total,invoice.vat,invoice.items.iter().map(|i|serde_json::json!([i.code,i.name,i.quantity,i.unit,i.price,i.vat_rate,i.vat,i.total])).collect::<Vec<_>>()]).to_string();
    let currency=invoice.currency.as_deref().unwrap_or("UNKNOWN");
    db.execute("INSERT OR IGNORE INTO invoice_revisions(invoice_id,buyer_id,buyer_kpp,supplier_kpp,invoice_date,content_fingerprint,currency,total_minor,vat_minor,supplier_inn) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",params![id,buyer,invoice.buyer_kpp,invoice.supplier_kpp,invoice.date,fingerprint,currency,invoice.total,invoice.vat,invoice.supplier])?;
    let revision:i64=db.query_row("SELECT id FROM invoice_revisions WHERE invoice_id=?1 AND content_fingerprint=?2",params![id,fingerprint],|r|r.get(0))?;
    for (n,i) in invoice.items.iter().enumerate() {
        db.execute("INSERT OR IGNORE INTO products(supplier_id,code,name) VALUES(?1,?2,?3)",params![supplier,i.code,i.name])?;
        let product:i64=db.query_row("SELECT id FROM products WHERE supplier_id=?1 AND code=?2",params![supplier,i.code],|r|r.get(0))?;
        let price=format!("{}.{:02}",i.price/100,i.price%100);
        db.execute("INSERT OR IGNORE INTO invoice_items(revision_id,product_id,ordinal,code,name,quantity,unit,unit_price,total_minor,vat_rate,vat_minor) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",params![revision,product,(n+1) as i64,i.code,i.name,i.quantity,i.unit,price,i.total,i.vat_rate,i.vat])?;
    }
    db.execute("INSERT OR IGNORE INTO invoice_sources(revision_id,message_id,attachment_id) VALUES(?1,?2,?3)",params![revision,message,attachment])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persistence_is_idempotent_without_supplier() {
        let db=rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE raw_messages(account TEXT,folder TEXT,validity INTEGER,uid INTEGER,raw BLOB);").unwrap();
        db.execute_batch(include_str!("../migrations/0002_mail_identity.sql")).unwrap();
        db.execute_batch(include_str!("../migrations/0003_document_analysis.sql")).unwrap();
        db.execute_batch(include_str!("../migrations/0004_organizations_invoices.sql")).unwrap();
        db.execute_batch("ALTER TABLE invoice_revisions ADD COLUMN supplier_inn TEXT;").unwrap();
        db.execute_batch("INSERT INTO mail_messages(id,account,raw) VALUES('m','a',x'00');
            INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m','1','test.pdf','application/pdf',x'00');
            INSERT INTO document_extractions(document_id,extractor,version,status) SELECT id,'pdf','2','completed' FROM documents;").unwrap();
        let extraction:i64=db.query_row("SELECT id FROM document_extractions",[],|r|r.get(0)).unwrap();
        let mut invoice=Invoice{number:"T-1".into(),date:"2026-03-12".into(),buyer:"500100732259".into(),supplier:Some("7707083893".into()),buyer_kpp:Some("500101001".into()),supplier_kpp:Some("773601001".into()),currency:Some("RUB".into()),total:184000,vat:33180,items:vec![Item{code:"00001".into(),name:"Деталь".into(),quantity:"2".into(),unit:"шт".into(),price:92000,vat_rate:"22%".into(),vat:33180,total:184000}]};
        let count=|table:&str|db.query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap();
        save(&db,extraction,&invoice).unwrap();
        assert_eq!(count("invoices"),1);
        save(&db,extraction,&invoice).unwrap();
        save(&db,extraction,&invoice).unwrap();
        for table in ["invoices","invoice_revisions","invoice_items","invoice_sources","products"] {assert_eq!(count(table),1);}
        invoice.date="2026-03-13".into();
        save(&db,extraction,&invoice).unwrap();
        assert_eq!(count("invoices"),1);
        assert_eq!(count("invoice_revisions"),2);
        assert_eq!(count("products"),1);
    }
    #[test]
    fn one_item_and_reject_wrong_total() {
        let s="Счет на оплату № Т-1 от 12 марта 2026 г.\nПоставщик ИНН 7707083893 КПП 773601001\nПокупатель ИНН 500100732259 КПП 500101001\nТовары (работы, услуги)\n1 00001   Деталь   2   шт   920,00   22%   331,80   1 840,00\nИтого: 1 840,00\nВ т.ч. НДС (22%): 331,80\nИтого с НДС: 1 840,00\nВсего наименований 1, на сумму 1 840,00 RUB";
        let i=parse(s).unwrap();
        assert_eq!(i.items[0].code,"00001");
        assert_eq!(i.total,184000);
        assert_eq!(i.currency.as_deref(), Some("RUB"));
        assert_eq!(i.supplier.as_deref(), Some("7707083893"));
        assert_eq!(i.buyer.as_str(), "500100732259");
        assert_eq!(i.buyer_kpp.as_deref(), Some("500101001"));
        assert_eq!(i.supplier_kpp.as_deref(), Some("773601001"));
        assert!(parse(&s.replace("Итого с НДС: 1 840,00","Итого с НДС: 1 841,00")).is_none());
        // Role ambiguity: buyer INN equal to supplier cannot be confirmed.
        assert!(parse(&s.replace("Поставщик ИНН 7707083893", "Поставщик ИНН 500100732259")).is_none());
        // Different explicit currency is preserved, missing currency is not guessed.
        let usd=parse(&s.replace("RUB", "USD")).unwrap();
        assert_eq!(usd.currency.as_deref(), Some("USD"));
        let missing=parse(&s.replace(" RUB", "")).unwrap();
        assert_eq!(missing.currency, None);
    }
}
