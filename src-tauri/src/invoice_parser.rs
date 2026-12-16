//! Narrow parser for the 1C invoice print form. Input must preserve column gaps.
#[derive(Debug, PartialEq)]
pub(super) struct Item {
    pub code: String, pub name: String, pub quantity: String, pub unit: String,
    pub price: i64, pub vat_rate: String, pub vat: i64, pub total: i64,
}
#[derive(Debug, PartialEq)]
pub(super) struct Invoice {
    pub number: String, pub date: String, pub supplier: String, pub buyer: String,
    pub total: i64, pub vat: i64, pub items: Vec<Item>,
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
    let inns=crate::inn::find_inns(body.split("Товары (работы, услуги)").next()?);
    if inns.len()!=2 { return None; }
    // Roles follow the supplier and buyer blocks, not numeric sorting.
    let supplier=inns.iter().min_by_key(|inn|body.find(inn.as_str()).unwrap_or(usize::MAX))?.clone();
    let buyer=inns.iter().find(|inn|**inn!=supplier)?.clone();
    let mut items=Vec::new();
    let mut prefix=String::new();
    let mut in_table=false;
    let mut total=None;
    let mut vat=None;
    let mut count=None;
    for line in body.lines() {
        let t=line.trim();
        if t.contains("Товары (работы, услуги)") { in_table=true; continue; }
        if let Some(s)=t.strip_prefix("Итого с НДС:") { total=money(s); }
        if t.starts_with("В т.ч. НДС") { vat=money(t.split_once(':')?.1); }
        if let Some(s)=t.strip_prefix("Всего наименований ") { count=s.split_once(',')?.0.parse::<usize>().ok(); }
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
    Some(Invoice{number:number.into(),date:format!("{year:04}-{month:02}-{day:02}"),supplier,buyer,total,vat,items})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_item_and_reject_wrong_total() {
        let s="Счет на оплату № Т-1 от 12 марта 2026 г.\nИНН 7707083893\nИНН 500100732259\nТовары (работы, услуги)\n1 00001   Деталь   2   шт   920,00   22%   331,80   1 840,00\nИтого: 1 840,00\nВ т.ч. НДС (22%): 331,80\nИтого с НДС: 1 840,00\nВсего наименований 1, на сумму 1 840,00 RUB";
        let i=parse(s).unwrap();
        assert_eq!(i.items[0].code,"00001");
        assert_eq!(i.total,184000);
        assert!(parse(&s.replace("Итого с НДС: 1 840,00","Итого с НДС: 1 841,00")).is_none());
    }
}
