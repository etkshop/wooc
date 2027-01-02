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
// The contract and bank details may precede the actual invoice form. Match
// a standalone heading, not an invoice number quoted in contract prose.
fn invoice_body(text: &str) -> Option<(&str, &str)> {
    let mut offset = 0;
    let mut found = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if let Some(title) = trimmed.strip_prefix("Счет на оплату").or_else(|| trimmed.strip_prefix("Счёт на оплату")) {
            if let Some(heading) = title.trim_start().strip_prefix('№') {
                if found.is_some() { return None; } // multiple forms in one PDF
                found = Some((heading.trim(), &text[offset+line.len()..]));
            }
        }
        offset += line.len();
    }
    found
}

pub(super) fn has_invoice_heading(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        line.strip_prefix("Счет на оплату").or_else(||line.strip_prefix("Счёт на оплату"))
            .is_some_and(|tail|tail.trim_start().starts_with('№'))
    })
}

fn invoice_date(date: &str) -> Option<String> {
    let d: Vec<_> = date.split_whitespace().collect();
    if d.len()!=4 || d[3]!="г." { return None; }
    let month = ["января","февраля","марта","апреля","мая","июня","июля","августа","сентября","октября","ноября","декабря"].iter().position(|m| *m==d[1])?+1;
    let day:u32=d[0].parse().ok()?;
    let year:u32=d[2].parse().ok()?;
    if !(1900..=9999).contains(&year) { return None; }
    let leap=year%4==0 && (year%100!=0 || year%400==0);
    let max_day=match month {2 if leap=>29,2=>28,4|6|9|11=>30,_=>31};
    if !(1..=max_day).contains(&day) { return None; }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn unique_inn(block: &str) -> Option<String> {
    let mut inns=std::collections::BTreeSet::new();
    for (pos,_) in block.match_indices("ИНН") {
        if let Some(inn)=labeled_inn(&block[pos..]) { inns.insert(inn); }
    }
    if inns.len()==1 { inns.into_iter().next() } else { None }
}

fn table_header(line: &str) -> bool {
    let words=line.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(words.as_str(),"№"|"Код"|"№ Код"|"Количество"|"Цена"|"Ставка"|"НДС"|"Ставка НДС"|"Сумма НДС"|"Сумма"|"Вес"|"Объем"|"Объём"|"Ед."|"Ед. изм.")
        || (!words.is_empty() && words.split_whitespace().all(|w| matches!(w,"№"|"Код"|"Количество"|"Цена"|"Ставка"|"НДС"|"Сумма"|"Вес"|"Объем"|"Объём"|"Ед."|"изм.")))
}

fn decimal(s: &str) -> bool {
    !s.is_empty() && s.len()<=24 && s.chars().all(|c|c.is_ascii_digit()||c==','||c=='.')
        && s.replace(',',".").parse::<f64>().is_ok_and(|v|v.is_finite()&&v>=0.0)
}

fn valid_quantity(s: &str) -> bool {
    decimal(s) && s.replace(',',".").parse::<f64>().is_ok_and(|v|v>0.0)
}

fn valid_unit(s: &str) -> bool {
    matches!(s.trim_end_matches('.').to_lowercase().as_str(),"шт"|"компл"|"комплект"|"ед"|"кг"|"м"|"м2"|"м3"|"упак"|"набор"|"пара"|"усл"|"т"|"л")
}

fn valid_code(s: &str) -> bool {
    !s.is_empty() && s.len()<=80 && s.chars().any(|c|c.is_ascii_digit())
        && s.chars().all(|c|c.is_alphanumeric()||matches!(c,'-'|'_'|'.'|'/'))
}

fn item_from_fields(code: &str, name: &str, quantity: &str, unit: &str, price: &str, rate: &str, vat: &str, total: &str) -> Option<Item> {
    if !valid_code(code) || name.trim().is_empty() || name.len()>2000 || !valid_quantity(quantity) || !valid_unit(unit) {return None;}
    if !rate.strip_suffix('%').is_some_and(decimal) && !matches!(rate,"Без НДС"|"без НДС") {return None;}
    let price=money(price)?;
    let vat=money(vat)?;
    let total=money(total)?;
    if vat>total {return None;}
    // Do not infer price, tax, weight or volume from neighbouring cells.
    Some(Item{code:code.into(),name:name.trim().into(),quantity:quantity.into(),unit:unit.into(),price,vat_rate:rate.into(),vat,total})
}

fn row_start(line: &str, expected: usize) -> Option<&str> {
    let mut head=line.split_whitespace();
    if head.next()?.parse::<usize>().ok()?!=expected {return None;}
    let code=head.next()?;
    if head.next().is_some() || !valid_code(code) {return None;}
    Some(code)
}

fn parse_layout_rows(lines: &[&str]) -> Option<Vec<Item>> {
    let mut items=Vec::new();
    let mut prefix=String::new();
    for line in lines {
        let t=line.trim();
        if t.is_empty() || table_header(t) {continue;}
        let cols=columns(line);
        let first=cols.first()?;
        let n=items.len()+1;
        let (code,name_index)=if let Some(code)=row_start(first,n) {(code,1)}
        else if first.parse::<usize>().ok()==Some(n) && cols.get(1).is_some_and(|s|valid_code(s)) {(cols[1].as_str(),2)}
        else {
            // Legacy layout extractor can emit a wrapped product-name line
            // before the numeric row. Do not treat numbers as name fragments.
            if cols.len()!=1 || t.chars().next()?.is_ascii_digit() {return None;}
            if !prefix.is_empty(){prefix.push(' ');}
            prefix.push_str(t);
            continue;
        };
        let name=if prefix.is_empty(){cols.get(name_index)?.clone()}else{format!("{} {}",std::mem::take(&mut prefix),cols.get(name_index)?)};
        let tail=&cols[name_index+1..];
        let (quantity,unit,values)=if let Some((q,u))=tail.first()?.split_once(' ').filter(|(q,u)|valid_quantity(q)&&valid_unit(u)) {
            (q,u,&tail[1..])
        } else {
            (tail.first()?.as_str(),tail.get(1)?.as_str(),&tail[2..])
        };
        if !(4..=6).contains(&values.len()) || !values[4..].iter().all(|v|decimal(v)) {return None;}
        items.push(item_from_fields(code,&name,quantity,unit,&values[0],&values[1],&values[2],&values[3])?);
    }
    if !prefix.is_empty() || items.is_empty(){return None;}
    Some(items)
}

// Fallback for extractors that emit the same table one cell per line.
// Only accept ordered rows with explicit quantity/unit/price/tax/amount;
// optional weight and volume cells are never interpreted as monetary data.
fn parse_vertical_rows(lines: &[&str], has_dimensions: bool) -> Option<Vec<Item>> {
    let lines:Vec<&str>=lines.iter().map(|l|l.trim()).filter(|l|!l.is_empty()&&!table_header(l)).collect();
    let mut items=Vec::new();
    let mut pos=0;
    while pos<lines.len() {
        let ordinal=items.len()+1;
        let code=if let Some(code)=row_start(lines[pos],ordinal) {pos+=1;code}
        else if lines[pos].parse::<usize>().ok()==Some(ordinal) {
            let code=*lines.get(pos+1)?;
            if !valid_code(code) {return None;}
            pos+=2;code
        } else {return None;};
        let start=pos;
        let mut candidates=Vec::new();
        for end in start+1..=(start+6).min(lines.len()) {
            let Some(values)=lines.get(end..end+6) else {continue;};
            let name=lines[start..end].join(" ");
            if let Some(item)=item_from_fields(code,&name,values[0],values[1],values[2],values[3],values[4],values[5]) {
                candidates.push((end+6,item));
            }
        }
        if candidates.len()!=1 {return None;}
        let (next,item)=candidates.pop()?;
        items.push(item);
        pos=next;
        if has_dimensions {
            // The final rows sometimes omit these cells. A row marker has
            // precedence over optional dimensions; never skip another row.
            for _ in 0..2 {
                let Some(line)=lines.get(pos) else {break;};
                if row_start(line,items.len()+1).is_some() || line.parse::<usize>().ok()==Some(items.len()+1) {break;}
                if !decimal(line) {break;}
                pos+=1;
            }
        }
        if items.len()>10_000{return None;}
    }
    if items.is_empty(){None}else{Some(items)}
}

fn total_after(lines: &[&str], label: &str) -> Option<i64> {
    let mut found=None;
    for (index,line) in lines.iter().enumerate() {
        if !line.starts_with(label){continue;}
        let (_,tail)=line.split_once(':')?;
        let value=if tail.trim().is_empty(){*lines.get(index+1)?}else{tail.trim()};
        let value=money(value)?;
        if found.is_some_and(|old|old!=value){return None;}
        found=Some(value);
    }
    found
}

pub(super) fn parse(text: &str) -> Option<Invoice> {
    let (heading,body)=invoice_body(text)?;
    let (number,date)=heading.split_once(" от ")?;
    let number=number.trim();
    if number.is_empty() || number.len()>100 || number.chars().any(char::is_whitespace) {return None;}
    let date=invoice_date(date)?;
    let (header,table)=body.split_once("Товары (работы, услуги)")?;
    // Only the explicit party block after the actual heading is used.
    // Contract parties, bank payment instructions and the receiver of the
    // invitation above that heading must not become the buyer.
    let supplier_block=header.split_once("Поставщик")?.1;
    let (supplier_block,buyer_block)=supplier_block.split_once("Покупатель")?;
    let buyer=unique_inn(buyer_block)?;
    let supplier=unique_inn(supplier_block);
    if supplier.is_none() && supplier_block.contains("ИНН") {return None;}
    if supplier.as_deref()==Some(buyer.as_str()){return None;}
    let buyer_kpp=labeled_kpp(buyer_block);
    let supplier_kpp=labeled_kpp(supplier_block);
    // Ignore the remaining column names on the same line as the table title.
    let rows=table.split_once('\n')?.1;
    let (rows,summary)=rows.split_once("Итого:")?;
    let lines:Vec<_>=rows.lines().collect();
    let has_dimensions=lines.iter().any(|l|l.contains("Вес")) || table.lines().next().is_some_and(|l|l.contains("Вес"));
    let summary=format!("Итого:{summary}");
    let totals:Vec<_>=summary.lines().map(str::trim).filter(|l|!l.is_empty()).collect();
    let total=total_after(&totals,"Итого с НДС:")?;
    let vat=total_after(&totals,"В т.ч. НДС")?;
    let count_line=totals.iter().find_map(|l|l.strip_prefix("Всего наименований "))?;
    let (count,rest)=count_line.split_once(',')?;
    let count=count.trim().parse::<usize>().ok()?;
    let amount=rest.trim().strip_prefix("на сумму ")?;
    let currency=amount.split_whitespace().last().filter(|token|token.len()==3 && token.chars().all(|c|c.is_ascii_alphabetic())).map(|s|s.to_ascii_uppercase());
    let amount=if currency.is_some(){amount.rsplit_once(char::is_whitespace)?.0.trim()}else{amount.trim()};
    if money(amount)?!=total{return None;}
    let valid=|items:&Vec<Item>|->bool{
        count==items.len() && !items.is_empty() &&
        items.iter().try_fold(0i64,|a,i|a.checked_add(i.total))==Some(total) &&
        items.iter().try_fold(0i64,|a,i|a.checked_add(i.vat))==Some(vat)
    };
    let items=parse_layout_rows(&lines).filter(&valid).or_else(||parse_vertical_rows(&lines,has_dimensions).filter(&valid))?;
    Some(Invoice{number:number.into(),date,buyer,supplier,buyer_kpp,supplier_kpp,currency,total,vat,items})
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
    fn contract_preface_and_vertical_table_keep_roles_and_exact_amounts() {
        let text="Договор поставки. Счет на оплату № ЧУЖОЙ от 1 января 2025 г.\nПолучатель: ИНН 7728168971\nСчёт на оплату № Т-42 от 22 декабря 2026 г.\nПоставщик:\nООО Поставщик, ИНН 7707083893 КПП 773601001\nПокупатель:\nООО Покупатель, ИНН 500100732259 КПП 500101001\n№\nКод\nТовары (работы, услуги)\nКоличество\nЦена\nСтавка\nНДС\nСумма НДС\nСумма\nВес\nОбъем\n1 УТ00001\nГидротолкатель ТЭ-50\n4\nшт\n100,00\n22%\n72,13\n400,00\n80\n0,172\n2 УТ00002\nКомандоконтроллер ККТ-61А\n1\nшт\n200,00\n22%\n36,07\n200,00\nИтого:\n600,00\n80\n0,172\nВ т.ч. НДС (22%):\n108,20\nИтого с НДС:\n600,00\nВсего наименований 2, на сумму 600,00 RUB\nДиректор";
        let invoice=parse(text).unwrap();
        assert_eq!(invoice.number,"Т-42");
        assert_eq!(invoice.date,"2026-12-22");
        assert_eq!(invoice.buyer,"500100732259");
        assert_eq!(invoice.supplier.as_deref(),Some("7707083893"));
        assert_eq!(invoice.items.len(),2);
        assert_eq!(invoice.items[0].quantity,"4");
        assert_eq!(invoice.items[1].name,"Командоконтроллер ККТ-61А");
        assert_eq!(invoice.total,60000);
        assert_eq!(invoice.vat,10820);
        assert!(parse(&text.replace("600,00 RUB","601,00 RUB")).is_none());
        assert!(parse(&text.replace("36,07","36,08")).is_none());
        assert!(parse(&text.replace("22 декабря","31 февраля")).is_none());
        assert!(parse(&text.replace("КПП 500101001","КПП 500101001 ИНН 7728168971")).is_none());
    }

    #[test]
    fn layout_columns_allow_separate_code_and_combined_quantity_with_dimensions() {
        let text="Счет на оплату № Т-9 от 12 марта 2026 г.\nПоставщик ИНН 7707083893\nПокупатель ИНН 500100732259\n№   Код   Товары (работы, услуги)   Количество   Цена   Ставка НДС   Сумма НДС   Сумма   Вес   Объем\n1   УТ00001   ККТ-61А   1 шт   200,00   22%   36,07   200,00   13   0,025\nИтого: 200,00   13   0,025\nВ т.ч. НДС (22%): 36,07\nИтого с НДС: 200,00\nВсего наименований 1, на сумму 200,00 RUB";
        let i=parse(text).unwrap();
        assert_eq!(i.items[0].name,"ККТ-61А");
        assert_eq!(i.items[0].total,20000);
        assert_eq!(i.items[0].quantity,"1");
        assert!(parse(&format!("{text}\n{text}")).is_none());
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
