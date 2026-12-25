"use client";
import {useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {FileSpreadsheet,Upload,CheckCircle2} from "lucide-react";

type Supplier={inn:string;name:string|null};
type Payment={documentNumber:string;postedDate:string;amountMinor:number;currency:string;payer:string;purpose:string;invoiceNumber:string|null;invoiceDate:string|null};
type ImportResult={rows:number;ignored:Record<string,number>;newCount:number;duplicates:number;conflicts:number;matched:number;unallocated:number;totalsByCurrency:Record<string,number>;preview:{payment:Payment;state:string;invoiceReference?:string|null}[];inserted:number;committed:boolean;reportHash:string};
const labels:Record<string,string>={other_operation:"Другие операции",counterparty_error:"Ошибка контрагента",non_customer:"Депозиты, возвраты и прочее",not_posted:"Не проведено банком",invalid_date:"Некорректная дата",invalid_amount:"Некорректная сумма",unsupported_currency:"Неподдерживаемая валюта",missing_fields:"Не хватает реквизитов",own_transfer:"Собственные переводы"};
const money=(n:number,code:string)=> (n/100).toLocaleString("ru-RU",{minimumFractionDigits:2,maximumFractionDigits:2})+" "+code;
export type InvoicePayment={state:"unknown"|"partial"|"paid"|"overpaid";receivedMinor:number;totalMinor?:number;currency?:string;payments:{documentNumber:string;bankNumber:string;date:string;amountMinor:number}[]};
export function InvoicePaymentPanel({payment}:{payment:InvoicePayment}){
  const state={unknown:"Подтверждённая оплата не найдена",partial:"Частичная оплата",paid:"Оплачен по выгрузке",overpaid:"Получено больше суммы счёта"}[payment.state];
  return <section className="mt-3 rounded border border-[var(--border)] p-2 text-xs">
    <div className="flex items-center justify-between gap-2"><span className="font-medium">Оплата</span><span className={payment.state==="paid"?"text-[var(--success)]":payment.state==="unknown"?"text-[var(--muted)]":"text-[var(--warning)]"}>{state}</span></div>
    {payment.state!=="unknown"&&<><p className="mt-1">Получено: <strong>{money(payment.receivedMinor,payment.currency??"")}</strong> из {money(payment.totalMinor??0,payment.currency??"")}</p>
    <details className="mt-2"><summary className="cursor-pointer">Платежи ({payment.payments.length})</summary>{payment.payments.map(p=><div key={p.documentNumber+"-"+p.date} className="mt-1 border-t border-[var(--border)] pt-1">{p.date} · {money(p.amountMinor,payment.currency??"")} · документ 1С {p.documentNumber}</div>)}</details></>}
    <p className="mt-1 text-[var(--muted)]">По импортированным поступлениям 1С. Не подтверждает отгрузку; отсутствие оплаты в файлах не означает задолженность.</p>
  </section>;
}
export default function PaymentImportPanel(){
  const [suppliers,setSuppliers]=useState<Supplier[]>([]);
  const [supplier,setSupplier]=useState("");
  const [file,setFile]=useState<File|null>(null);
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
      setResult(next);
    }catch(e){setError(String(e));}finally{running.current=false;setBusy(false);}
  };
  return <div className="min-h-0 flex-1 overflow-y-auto p-4 text-xs">
    <div className="mx-auto max-w-4xl space-y-3">
      <header><h1 className="flex items-center gap-2 text-base font-semibold"><FileSpreadsheet size={18}/>Импорт оплат из 1С</h1><p className="mt-1 text-[var(--muted)]">Загрузите XLSX со списком движений денежных средств. Сохраняются только проведённые оплаты клиентов. Исходный файл не копируется и не передаётся в AI.</p></header>
      <section className="space-y-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        <label className="block">Получатель платежей<select disabled={busy||loading} className="mt-1 block w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" value={supplier} onChange={e=>{setSupplier(e.target.value);setResult(null);setError("");}}><option value="">Выберите собственную организацию</option>{suppliers.map(s=><option key={s.inn} value={s.inn}>{s.name??"Организация"} · ИНН {s.inn}</option>)}</select></label>
        {!loading&&!suppliers.length&&<p className="text-[var(--warning)]">Собственная организация ещё не распознана из счетов. Сначала обработайте исходящий счёт.</p>}
        <label className="block">Файл отчёта<input disabled={busy} type="file" accept=".xlsx" className="mt-1 block w-full rounded border border-[var(--border)] p-2" onChange={e=>{setFile(e.target.files?.[0]??null);setResult(null);setError("");}}/></label>
        <div className="flex flex-wrap items-center gap-2"><button type="button" disabled={!file||!supplier||busy} onClick={()=>void run(false)} className="flex items-center gap-1 rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-50"><Upload size={14}/>{busy?"Обработка…":"Проверить файл"}</button><span className="text-[var(--muted)]">До 4 МиБ; большие отчёты разделите по периодам.</span></div>
      </section>
      {error&&<p role="alert" className="rounded border border-[var(--border)] p-3 text-[var(--error)]">{error}</p>}
      {result&&<section className="space-y-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
        {result.committed&&<div role="status" className="flex items-center gap-2 font-medium text-[var(--success)]"><CheckCircle2 size={16}/>Добавлено платежей: {result.inserted}</div>}
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          {[["Операций в файле",result.rows],["Новых платежей",result.newCount],["Связаны со счетами",result.matched],["Без связи",result.unallocated]].map(([label,n])=><div key={label} className="rounded border border-[var(--border)] p-2"><span className="block text-[var(--muted)]">{label}</span><strong className="text-lg tabular-nums">{n}</strong></div>)}
        </div>
        <p>Повторные записи: {result.duplicates} · исключено: {Object.values(result.ignored).reduce((a,b)=>a+b,0)} · конфликтов: {result.conflicts}</p>
        {Object.entries(result.totalsByCurrency).map(([code,n])=><p key={code}>Сумма новых поступлений: <strong>{money(n,code)}</strong></p>)}
        {result.conflicts>0&&<p role="alert" className="text-[var(--error)]">Найдены различия по уже существующим номерам документов. Импорт заблокирован, прежние платежи не изменены. Проверьте выгрузку.</p>}
        <details><summary className="cursor-pointer text-[var(--muted)]">Причины исключения операций</summary>{Object.entries(result.ignored).map(([reason,n])=><p key={reason}>{labels[reason]??reason}: {n}</p>)}</details>
        {!result.committed&&<button type="button" disabled={busy||result.newCount===0||result.conflicts>0} onClick={()=>void run(true)} className="rounded bg-[var(--accent)] px-3 py-2 text-[var(--on-accent)] disabled:opacity-50">Импортировать {result.newCount} платежей</button>}
        <p className="text-[var(--muted)]">Связь требует точного номера и даты счёта, валюты, получателя и покупателя (ИНН либо название). Неоднозначные оплаты сохраняются без привязки.</p>
        {!!result.preview.length&&<details open><summary className="cursor-pointer font-medium">Первые {result.preview.length} записей</summary><div className="mt-2 overflow-x-auto"><table className="w-full text-left"><thead><tr className="text-[var(--muted)]"><th className="p-2">Дата / документ</th><th className="p-2">Плательщик</th><th className="p-2 text-right">Сумма</th><th className="p-2">Счёт</th><th className="p-2">Связь</th></tr></thead><tbody>{result.preview.map((r,i)=><tr key={i} className="border-t border-[var(--border)]"><td className="p-2 whitespace-nowrap">{r.payment.postedDate}<span className="block text-[var(--muted)]">{r.payment.documentNumber}</span></td><td className="p-2 break-words">{r.payment.payer}</td><td className="p-2 whitespace-nowrap text-right">{money(r.payment.amountMinor,r.payment.currency)}</td><td className="p-2" title={r.payment.purpose}>{r.payment.invoiceNumber??"—"}<span className="block text-[var(--muted)]">{r.payment.invoiceDate??""}</span></td><td className="p-2">{r.state==="matched"?"Найдена":r.state==="conflict"?"Конфликт":"Нет точной связи"}</td></tr>)}</tbody></table></div></details>}
      </section>}
    </div>
  </div>;
}
