"use client";
import {useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {FileSpreadsheet,Upload,CheckCircle2,Search,History,AlertCircle} from "lucide-react";

type Supplier={inn:string;name:string|null};
type Payment={documentNumber:string;postedDate:string;amountMinor:number;currency:string;payer:string;purpose:string;invoiceNumber:string|null;invoiceDate:string|null};
type Correction={id:number;oldFingerprint:string;newFingerprint:string;old:Payment;new:Payment};
type ImportResult={corrections?:Correction[];rows:number;ignored:Record<string,number>;newCount:number;duplicates:number;conflicts:number;matched:number;unallocated:number;totalsByCurrency:Record<string,number>;preview:{payment:Payment;state:string;invoiceReference?:string|null}[];inserted:number;committed:boolean;reportHash:string};
const labels:Record<string,string>={other_operation:"Другие операции",counterparty_error:"Ошибка контрагента",non_customer:"Депозиты, возвраты и прочее",not_posted:"Не проведено банком",invalid_date:"Некорректная дата",invalid_amount:"Некорректная сумма",unsupported_currency:"Неподдерживаемая валюта",missing_fields:"Не хватает реквизитов",own_transfer:"Собственные переводы"};
const money=(n:number,code:string)=> (n/100).toLocaleString("ru-RU",{minimumFractionDigits:2,maximumFractionDigits:2})+" "+code;
export type InvoicePayment={state:"unknown"|"partial"|"paid"|"overpaid";receivedMinor:number;totalMinor?:number;currency?:string;payments:{documentNumber:string;bankNumber:string;date:string;amountMinor:number;manual?:boolean}[]};
export function InvoicePaymentPanel({payment}:{payment:InvoicePayment}){
  const state={unknown:"Подтверждённая оплата не найдена",partial:"Частичная оплата",paid:"Оплачен по выгрузке",overpaid:"Получено больше суммы счёта"}[payment.state];
  return <section className="mt-3 rounded border border-[var(--border)] p-2 text-xs">
    <div className="flex items-center justify-between gap-2"><span className="font-medium">Оплата</span><span className={payment.state==="paid"?"text-[var(--success)]":payment.state==="unknown"?"text-[var(--muted)]":"text-[var(--warning)]"}>{state}</span></div>
    {payment.state!=="unknown"&&<><p className="mt-1">Получено: <strong>{money(payment.receivedMinor,payment.currency??"")}</strong> из {money(payment.totalMinor??0,payment.currency??"")}</p>
    <details className="mt-2"><summary className="cursor-pointer">Платежи ({payment.payments.length})</summary>{payment.payments.map(p=><div key={p.documentNumber+"-"+p.date} className="mt-1 border-t border-[var(--border)] pt-1">{p.date} · {money(p.amountMinor,payment.currency??"")} · документ 1С {p.documentNumber}{p.manual?" · ручная связь":""}</div>)}</details></>}
    <p className="mt-1 text-[var(--muted)]">По импортированным поступлениям 1С. Не подтверждает отгрузку; отсутствие оплаты в файлах не означает задолженность.</p>
  </section>;
}
type ReviewRow={id:number;payment:Payment;manualReference:string|null;valid:boolean};
type ReviewPage={items:ReviewRow[];nextCursor:number|null};
type Candidate={reference:string;number:string;date:string;totalMinor:number;currency:string;buyer:string};
type HistoryRow={reference:string;action:string;reason:string;createdAt:number};
function ManualPaymentReview({supplier}:{supplier:string}){
  const [page,setPage]=useState<ReviewPage|null>(null);
  const [view,setView]=useState<"attention"|"manual"|"all">("attention");
  const [notice,setNotice]=useState("");
  const [cursor,setCursor]=useState<number|null>(null);
  const [selected,setSelected]=useState<ReviewRow|null>(null);
  const [candidates,setCandidates]=useState<{items:Candidate[];total:number}|null>(null);
  const [query,setQuery]=useState("");
  const [reference,setReference]=useState("");
  const [reason,setReason]=useState("");
  const [history,setHistory]=useState<HistoryRow[]|null>(null);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const running=useRef(false);
  const run=async(action:()=>Promise<void>)=>{
    if(running.current)return;
    running.current=true;setBusy(true);setError("");
    try{await action();}catch(e){setError(String(e));}finally{running.current=false;setBusy(false);}
  };
  const load=async(before:number|null)=>{
    const data=await invoke<ReviewPage>("payment_review_page",{supplierInn:supplier,before});
    setPage(data);setCursor(before);setSelected(null);setCandidates(null);setHistory(null);
  };
  const choose=(row:ReviewRow)=>void run(async()=>{
    setSelected(row);setReference("");setReason("");setQuery("");setCandidates(null);setHistory(null);
    if(!row.manualReference)setCandidates(await invoke("payment_link_candidates",{paymentId:row.id,query:""}));
  });
  const save=(unlink:boolean)=>void run(async()=>{
    if(!selected)return;
    await invoke("payment_change_link",{paymentId:selected.id,reference:unlink?null:reference,expected:selected.manualReference,reason});
    setNotice(unlink?"Ручная привязка отменена.":"Платёж привязан к счёту.");
    await load(cursor);
  });
  const visible=(page?.items??[]).filter(row=>view==="all"||(view==="manual"?!!row.manualReference:!row.valid));
  return <section className="space-y-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
    <div className="flex items-center justify-between gap-2"><h2 className="text-sm font-medium">Сопоставление платежей</h2><button disabled={busy} type="button" className="rounded border border-[var(--border)] px-2 py-1" onClick={()=>void run(()=>load(null))}>Обновить список</button></div>
    <p className="text-[var(--muted)]">Выберите платёж, затем счёт. Банковская запись не меняется.</p>
    {!page&&!busy&&<button type="button" onClick={()=>void run(()=>load(null))} className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)]">Показать платежи</button>}
    {notice&&<p role="status" className="text-[var(--success)]">{notice}</p>}
    {page&&<div className="flex flex-wrap gap-1">{([["attention","Требуют внимания"],["manual","Ручные связи"],["all","Все на странице"]] as const).map(([key,label])=><button type="button" key={key} disabled={busy} aria-pressed={view===key} onClick={()=>{setView(key);setSelected(null);}} className={`rounded px-2 py-1 ${view===key?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}>{label} ({page.items.filter(row=>key==="all"||(key==="manual"?!!row.manualReference:!row.valid)).length})</button>)}</div>}
    {error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
    {busy&&<p role="status">Загрузка…</p>}
    {page&&<><div className="divide-y divide-[var(--border)]">{visible.map(row=><button type="button" disabled={busy} key={row.id} onClick={()=>choose(row)} aria-pressed={selected?.id===row.id} className={`flex w-full items-center gap-2 rounded px-2 py-2 text-left hover:bg-[var(--hover)] ${selected?.id===row.id?"bg-[var(--selected)]":""}`}><span className="min-w-0 flex-1"><span className="block truncate">{row.payment.payer}</span><span className="text-[var(--muted)]">{row.payment.postedDate} · {row.payment.documentNumber} · {row.manualReference?(row.valid?"Ручная связь":"Связь требует проверки"):"Без связи"}</span></span><strong>{money(row.payment.amountMinor,row.payment.currency)}</strong></button>)}</div>
    {!visible.length&&<p className="py-3 text-[var(--muted)]">На этой странице нет платежей по выбранному фильтру.{page.nextCursor!==null?" Проверьте следующую страницу.":""}</p>}
    <div className="flex gap-2">{cursor!==null&&<button disabled={busy} type="button" onClick={()=>void run(()=>load(null))}>В начало</button>}{page.nextCursor!==null&&<button disabled={busy} type="button" onClick={()=>void run(()=>load(page.nextCursor))}>Следующая страница →</button>}</div></>}
    {selected&&<div className="space-y-2 rounded border border-[var(--border)] p-2">
      <div className="flex items-center justify-between gap-2"><strong>{selected.payment.payer} · {money(selected.payment.amountMinor,selected.payment.currency)}</strong><button type="button" disabled={busy} onClick={()=>setSelected(null)} aria-label="Закрыть выбранный платёж">✕</button></div><p className="text-[var(--muted)]">{selected.payment.postedDate} · документ 1С {selected.payment.documentNumber}</p>
      <details><summary className="cursor-pointer text-[var(--muted)]">Назначение платежа</summary><p className="mt-1 whitespace-pre-wrap break-words">{selected.payment.purpose}</p></details>
      {selected.manualReference?<p>Ручная связь: {selected.manualReference}</p>:<>
        <form className="flex gap-2" onSubmit={e=>{e.preventDefault();void run(async()=>{setReference("");setCandidates(await invoke("payment_link_candidates",{paymentId:selected.id,query}));});}}><input aria-label="Номер счёта" placeholder="Поиск по номеру" disabled={busy} value={query} onChange={e=>setQuery(e.target.value)} className="min-w-0 flex-1 rounded border border-[var(--border)] bg-[var(--input)] p-1"/><button disabled={busy} type="submit">Найти</button></form>
        {candidates&&<><select aria-label="Счёт для привязки" disabled={busy} value={reference} onChange={e=>setReference(e.target.value)} className="w-full rounded border border-[var(--border)] bg-[var(--input)] p-2"><option value="">Выберите счёт</option>{candidates.items.map(c=><option key={c.reference} value={c.reference}>{c.number} · {c.date} · {money(c.totalMinor,c.currency)} · {c.buyer}</option>)}</select><p className="text-[var(--muted)]">{candidates.total===0?"Подходящих счетов не найдено. Проверьте реквизиты и наличие счёта в архиве.":`Показано ${candidates.items.length} из ${candidates.total}.`}</p></>}
      </>}
      <label className="block">Основание решения<textarea disabled={busy} value={reason} onChange={e=>setReason(e.target.value)} className="mt-1 w-full rounded border border-[var(--border)] bg-[var(--input)] p-1" rows={2}/></label>
      <div className="flex flex-wrap gap-2"><button type="button" disabled={busy||!reason.trim()||(!selected.manualReference&&!reference)} onClick={()=>save(!!selected.manualReference)} className="rounded bg-[var(--accent)] px-2 py-1 text-[var(--on-accent)] disabled:opacity-50">{selected.manualReference?"Отменить ручную связь":"Подтвердить привязку"}</button><button type="button" disabled={busy} onClick={()=>void run(async()=>setHistory(await invoke<HistoryRow[]>("payment_link_history",{paymentId:selected.id})))}>История решений</button><button type="button" disabled={busy} onClick={()=>setSelected(null)}>Закрыть</button></div>
      {history&&<div className="space-y-1">{history.length?history.map((h,i)=><p key={i}>{new Date(h.createdAt*1000).toLocaleString("ru-RU")} · {h.action==="link"?"Привязка":"Отмена"} · {h.reference} · {h.reason}</p>):<p>История пуста.</p>}</div>}
    </div>}
  </section>;
}
function CorrectionHistory({supplier}:{supplier:string}){
  const [data,setData]=useState<{items:{id:number;old:Payment;new:Payment;reason:string;createdAt:number}[];nextCursor:number|null}|null>(null);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const load=async(before:number|null)=>{
    setBusy(true);setError("");
    try{setData(await invoke("payment_correction_history",{supplierInn:supplier,before}));}catch(e){setError(String(e));}finally{setBusy(false);}
  };
  return <section className="space-y-2 rounded-lg border border-[var(--border)] p-3"><div className="flex justify-between"><strong>История исправлений платежей</strong><button disabled={busy} type="button" onClick={()=>void load(null)}>Обновить</button></div>{error&&<p role="alert">{error}</p>}{data&&<>{data.items.map(h=><details key={h.id}><summary>{h.new.documentNumber} · {money(h.old.amountMinor,h.old.currency)} → {money(h.new.amountMinor,h.new.currency)} · {new Date(h.createdAt*1000).toLocaleString("ru-RU")}</summary><p>Основание: {h.reason}</p><p>Было: {h.old.postedDate} · {h.old.purpose}</p><p>Стало: {h.new.postedDate} · {h.new.purpose}</p></details>)}{!data.items.length&&<p>Нет исправлений.</p>}{data.nextCursor!==null&&<button disabled={busy} type="button" onClick={()=>void load(data.nextCursor)}>Следующая страница →</button>}</>}</section>;
}
export default function PaymentImportPanel(){
  const [tab,setTab]=useState<"import"|"review"|"history">("import");
  const [suppliers,setSuppliers]=useState<Supplier[]>([]);
  const [supplier,setSupplier]=useState("");
  const [file,setFile]=useState<File|null>(null);
  const [correctionReason,setCorrectionReason]=useState("");
  const [correctionId,setCorrectionId]=useState<number|null>(null);
  const [notice,setNotice]=useState("");
  const [result,setResult]=useState<ImportResult|null>(null);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const [loading,setLoading]=useState(true);
  const running=useRef(false);
  useEffect(()=>{
    let active=true;
    invoke<Supplier[]>("payment_import_suppliers").then(rows=>{if(active){setSuppliers(rows);if(rows.length===1)setSupplier(rows[0].inn);}})
      .catch(e=>{if(active)setError(String(e));}).finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[]);
  const run=async(commit:boolean)=>{
    if(!file||!supplier||running.current||(commit&&(!result||result.committed||result.conflicts>0)))return;
    if(file.size>4*1024*1024||!file.name.toLowerCase().endsWith(".xlsx")){setError("Выберите XLSX не более 4 МиБ.");return;}
    running.current=true;setBusy(true);setError("");
    try{
      const bytes=Array.from(new Uint8Array(await file.arrayBuffer()));
      const next=await invoke<ImportResult>("payment_import_xlsx",{bytes,supplierInn:supplier,commit,expectedHash:commit?result?.reportHash??null:null});
      setResult(next);setCorrectionId(null);setCorrectionReason("");
    }catch(e){setError(String(e));}finally{running.current=false;setBusy(false);}
  };
  const correct=async(c:Correction)=>{
    if(!file||!supplier||!result||!correctionReason.trim()||running.current)return;
    running.current=true;setBusy(true);setError("");
    try{
      const bytes=Array.from(new Uint8Array(await file.arrayBuffer()));
      await invoke("payment_correct_xlsx",{bytes,supplierInn:supplier,reportHash:result.reportHash,paymentId:c.id,oldFingerprint:c.oldFingerprint,newFingerprint:c.newFingerprint,reason:correctionReason});
      setNotice("Исправление сохранено.");setResult(null);setCorrectionId(null);setCorrectionReason("");
      setResult(await invoke<ImportResult>("payment_import_xlsx",{bytes,supplierInn:supplier,commit:false,expectedHash:null}));
    }catch(e){setError(String(e));}finally{running.current=false;setBusy(false);}
  };
  return <div className="min-h-0 flex-1 overflow-y-auto p-4 text-xs">
    <div className="mx-auto max-w-4xl space-y-3">
      <header><h1 className="flex items-center gap-2 text-base font-semibold"><FileSpreadsheet size={18}/>Оплаты из 1С</h1><p className="mt-1 text-[var(--muted)]">Загрузка банковских поступлений и их связь со счетами.</p></header>
      <section className="space-y-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <label className="block">Получатель платежей<select disabled={busy||loading} className="mt-1 block w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" value={supplier} onChange={e=>{setSupplier(e.target.value);setResult(null);setError("");setNotice("");setCorrectionId(null);setCorrectionReason("");}}><option value="">Выберите собственную организацию</option>{suppliers.map(s=><option key={s.inn} value={s.inn}>{s.name??"Организация"} · ИНН {s.inn}</option>)}</select></label>
        {!loading&&!suppliers.length&&<p className="text-[var(--warning)]">Собственная организация ещё не распознана из счетов. Сначала обработайте исходящий счёт.</p>}
      </section>
      <nav aria-label="Работа с оплатами" className="flex flex-wrap gap-1 rounded-lg border border-[var(--border)] p-1">{([["import","Загрузка отчёта",Upload],["review","Сопоставление",Search],["history","История исправлений",History]] as const).map(([key,label,Icon])=><button key={key} type="button" disabled={busy} aria-pressed={tab===key} onClick={()=>setTab(key)} className={`flex items-center gap-1.5 rounded px-3 py-1.5 ${tab===key?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}><Icon size={14}/>{label}</button>)}</nav>
      {tab==="import"&&<><section className="space-y-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <label className="block">Файл отчёта<input disabled={busy} type="file" accept=".xlsx" className="mt-1 block w-full rounded border border-[var(--border)] p-2" onChange={e=>{setFile(e.target.files?.[0]??null);setResult(null);setError("");setNotice("");setCorrectionId(null);setCorrectionReason("");}}/></label>
        <div className="flex flex-wrap items-center gap-2"><button type="button" disabled={!file||!supplier||busy} onClick={()=>void run(false)} className="flex items-center gap-1 rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-50"><Upload size={14}/>{busy?"Обработка…":"Проверить файл"}</button><span className="text-[var(--muted)]">XLSX до 4 МиБ · файл не сохраняется в приложении</span></div>
      </section>
      {notice&&<p role="status" className="text-[var(--success)]">{notice}</p>}
      {result&&<section className="space-y-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        {result.committed&&<div role="status" className="flex items-center gap-2 font-medium text-[var(--success)]"><CheckCircle2 size={16}/>Добавлено платежей: {result.inserted}</div>}
        {!result.committed&&result.conflicts===0&&<p role="status" className="font-medium">{result.newCount?"Файл проверен. Можно импортировать.":"Новых платежей нет."}</p>}
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {[["Операций в файле",result.rows],["Новых платежей",result.newCount],["Связаны со счетами",result.matched],["Без связи",result.unallocated]].map(([label,n])=><div key={label} className="rounded border border-[var(--border)] p-2"><span className="block text-[var(--muted)]">{label}</span><strong className="text-lg tabular-nums">{n}</strong></div>)}
        </div>
        <p className="text-[var(--muted)]">Уже сохранено: {result.duplicates} · пропущено: {Object.values(result.ignored).reduce((a,b)=>a+b,0)}</p>
        {Object.entries(result.totalsByCurrency).map(([code,n])=><p key={code}>Сумма новых поступлений: <strong>{money(n,code)}</strong></p>)}
        {result.conflicts>0&&<div role="alert" className="flex gap-2 rounded border border-[var(--warning)] p-2 text-[var(--warning)]"><AlertCircle size={16} className="shrink-0"/><div><strong>Конфликтов: {result.conflicts}</strong><p>Импорт приостановлен. Сверьте предложенные исправления с 1С. Неоднозначные записи остаются заблокированы.</p></div></div>}
        {!!result.corrections?.length&&<div className="space-y-2 rounded border border-[var(--border)] p-2"><strong>Исправления с подтверждённой идентичностью платежа</strong><p className="text-[var(--muted)]">Исправляйте по одному после сверки с 1С. При изменении назначения ручная связь отменяется с записью в истории.</p>{result.corrections.map(c=><div key={c.id} className="space-y-1 border-t border-[var(--border)] pt-2"><strong>{c.new.documentNumber} · {c.new.payer}</strong><div className="grid gap-2 sm:grid-cols-2"><div>Было: {money(c.old.amountMinor,c.old.currency)} · {c.old.postedDate}<p className="break-words">{c.old.purpose}</p></div><div>Стало: {money(c.new.amountMinor,c.new.currency)} · {c.new.postedDate}<p className="break-words">{c.new.purpose}</p></div></div>{correctionId===c.id?<><label>Основание<textarea disabled={busy} value={correctionReason} onChange={e=>setCorrectionReason(e.target.value)} className="block w-full rounded border border-[var(--border)] bg-[var(--input)] p-1"/></label><button disabled={busy||!correctionReason.trim()} type="button" onClick={()=>void correct(c)} className="rounded bg-[var(--accent)] px-2 py-1 text-[var(--on-accent)] disabled:opacity-50">Подтвердить исправление</button> <button disabled={busy} type="button" onClick={()=>setCorrectionId(null)}>Отмена</button></>:<button disabled={busy} type="button" onClick={()=>{setCorrectionId(c.id);setCorrectionReason("");}}>Сверить и исправить</button>}</div>)}</div>}
        <details><summary className="cursor-pointer text-[var(--muted)]">Причины исключения операций</summary>{Object.entries(result.ignored).map(([reason,n])=><p key={reason}>{labels[reason]??reason}: {n}</p>)}</details>
        {!result.committed&&<button type="button" disabled={busy||result.newCount===0||result.conflicts>0} onClick={()=>void run(true)} className="rounded bg-[var(--accent)] px-3 py-2 text-[var(--on-accent)] disabled:opacity-50">Импортировать {result.newCount} платежей</button>}
        <p className="text-[var(--muted)]">Связь требует точного номера и даты счёта, валюты, получателя и покупателя (ИНН либо название). Неоднозначные оплаты сохраняются без привязки.</p>
        {result.committed&&result.unallocated>0&&<button type="button" onClick={()=>setTab("review")} className="rounded border border-[var(--border)] px-3 py-1.5 hover:bg-[var(--hover)]">Сопоставить платежи без связи ({result.unallocated}) →</button>}
        {!!result.preview.length&&<details><summary className="cursor-pointer font-medium">Первые {result.preview.length} записей</summary><div className="mt-2 overflow-x-auto"><table className="w-full text-left"><thead><tr className="text-[var(--muted)]"><th className="p-2">Дата / документ</th><th className="p-2">Плательщик</th><th className="p-2 text-right">Сумма</th><th className="p-2">Счёт</th><th className="p-2">Связь</th></tr></thead><tbody>{result.preview.map((r,i)=><tr key={i} className="border-t border-[var(--border)]"><td className="p-2 whitespace-nowrap">{r.payment.postedDate}<span className="block text-[var(--muted)]">{r.payment.documentNumber}</span></td><td className="p-2 break-words">{r.payment.payer}</td><td className="p-2 whitespace-nowrap text-right">{money(r.payment.amountMinor,r.payment.currency)}</td><td className="p-2" title={r.payment.purpose}>{r.payment.invoiceNumber??"—"}<span className="block text-[var(--muted)]">{r.payment.invoiceDate??""}</span></td><td className="p-2">{r.state==="matched"?"Найдена":r.state==="conflict"?"Конфликт":"Нет точной связи"}</td></tr>)}</tbody></table></div></details>}
      </section>}
      </>}
      {error&&<p role="alert" className="rounded border border-[var(--border)] p-3 text-[var(--error)]">{error}</p>}
      {tab!=="import"&&!supplier&&<p className="text-[var(--muted)]">Выберите получателя платежей.</p>}
      {supplier&&tab==="review"&&<ManualPaymentReview key={supplier} supplier={supplier}/>}
      {supplier&&tab==="history"&&<CorrectionHistory key={"history-"+supplier} supplier={supplier}/>}
    </div>
  </div>;
}
