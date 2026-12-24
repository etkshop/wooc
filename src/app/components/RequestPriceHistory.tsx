"use client";

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { createLatestRequestGuard } from "../customerProfileRequests";

type Candidate = {
  key: string; name: string; article: string; manufacturer: string; unit: string;
  currency: string; vatRate: string; documentType: string; matchKind: string;
  lastMinor: number | null; lastDateUtc: number | null; priceCount: number;
  sources: {reference:string; dateUtc:number; priceMinor:number|null; organizationName:string|null}[];
};
type History = {items:{itemId:number;name:string;candidates:Candidate[]}[];organizationId?:number|null;note:string};
type SourceDetail = {messages?:{login:string;header:unknown}[];documents?:{filename?:string}[];note?:string};
const money = (v:number|null,currency:string)=>v==null?"—":(v/100).toLocaleString("ru-RU",{minimumFractionDigits:2,maximumFractionDigits:2})+" "+currency;
const date = (v:number|null)=>v && v>0?new Date(v*1000).toLocaleDateString("ru-RU",{timeZone:"UTC"}):"—";
const matches:Record<string,string>={name_and_article:"Название и артикул",name_only:"Только название",article_only:"Только артикул"};
const button="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50";

export default function RequestPriceHistory({attachmentId,onOpenMail}:{attachmentId:number;onOpenMail?:(login:string,header:unknown)=>void}){
  const [history,setHistory]=useState<History|null>(null);
  const [loading,setLoading]=useState(false);
  const [error,setError]=useState("");
  const [source,setSource]=useState<{reference:string;data:SourceDetail|null;error:string}|null>(null);
  const guard=useRef(createLatestRequestGuard());
  const detailGuard=useRef(createLatestRequestGuard());
  const pending=useRef(false);
  useEffect(()=>{
    return ()=>{guard.current.cancel();detailGuard.current.cancel();};
  },[]);
  const load=async()=>{
    if(pending.current)return;
    pending.current=true;
    const token=guard.current.begin();
    detailGuard.current.cancel();setSource(null);setHistory(null);setError("");setLoading(true);
    try{
      const data=await invoke<History>("equipment_request_history",{attachmentId});
      if(guard.current.isCurrent(token))setHistory(data);
    }catch(cause){if(guard.current.isCurrent(token))setError(String(cause));}
    finally{pending.current=false;if(guard.current.isCurrent(token))setLoading(false);}
  };
  const openSource=async(reference:string)=>{
    const token=detailGuard.current.begin();
    setSource({reference,data:null,error:""});
    try{
      const data=await invoke<SourceDetail>("commercial_analytics_drilldown",{reference});
      if(detailGuard.current.isCurrent(token))setSource({reference,data,error:""});
    }catch(cause){if(detailGuard.current.isCurrent(token))setSource({reference,data:null,error:String(cause)});}
  };
  return <section className="mt-3 space-y-2 border-t border-[var(--border)] pt-3" aria-label="История цен по заявке">
    <div className="flex items-center justify-between gap-2"><h4 className="font-medium">Исторические предложения</h4><button type="button" className={button} disabled={loading} onClick={()=>void load()}>{loading?"Поиск…":history?"Обновить":"Найти цены"}</button></div>
    {!history&&!loading&&!error&&<p className="text-[var(--muted)]">Локальный поиск по ранее выставленным счетам и проверенным КП.</p>}
    {error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
    {history&&<><p className="text-[var(--muted)]">{history.note}</p>
      {history.items.map(item=><div key={item.itemId} className="rounded border border-[var(--border)] p-2">
        <h5 className="font-medium">{item.name}</h5>
        {!item.candidates.length&&<p className="text-[var(--muted)]">Подходящих исторических цен не найдено.</p>}
        {item.candidates.map(c=><details key={c.key} className="mt-1 rounded bg-[var(--background)] p-2">
          <summary className="cursor-pointer"><span className="font-medium">{money(c.lastMinor,c.currency)}</span> / {c.unit} · {date(c.lastDateUtc)} · {c.documentType==="payment_invoice"?"Счёт":"КП"}</summary>
          <p className="mt-1 break-words">{c.name} {[c.article,c.manufacturer].filter(Boolean).join(" · ")}</p>
          <p className="text-[var(--muted)]">{matches[c.matchKind]??"Кандидат"} · НДС {c.vatRate||"неизвестно"} · ценовых наблюдений {c.priceCount}. Сверьте исполнение.</p>
          {c.sources.filter(s=>s.priceMinor!=null).slice(0,5).map((s,i)=><button type="button" key={s.reference+":"+i} onClick={()=>void openSource(s.reference)} className="mt-1 block w-full rounded border border-[var(--border)] p-1.5 text-left hover:bg-[var(--hover)]">{date(s.dateUtc)} · {money(s.priceMinor,c.currency)} · {s.organizationName??"Клиент не определён"} · {s.reference}</button>)}
        </details>)}
      </div>)}
      {!history.items.length&&<p className="text-[var(--muted)]">Нет распознанных позиций для поиска.</p>}
    </>}
    {source&&<div className="rounded border border-[var(--border)] p-2">
      <div className="flex items-center justify-between"><strong>Источник: {source.reference}</strong><button type="button" className={button} onClick={()=>{detailGuard.current.cancel();setSource(null);}}>Закрыть</button></div>
      {source.error?<p role="alert" className="text-[var(--error)]">{source.error}</p>:!source.data?<p>Загрузка источника…</p>:<>
        {source.data.documents?.map((d,i)=><p key={i}>{d.filename??"Документ"}</p>)}
        {source.data.messages?.map((m,i)=><div key={i}>{onOpenMail?<button type="button" className={button} onClick={()=>onOpenMail(m.login,m.header)}>{String((m.header as Record<string,unknown>)?.subject??"Письмо")}</button>:<p>{String((m.header as Record<string,unknown>)?.subject??"Письмо")} · {m.login}</p>}</div>)}
        {source.data.note&&<p className="text-[var(--muted)]">{source.data.note}</p>}
      </>}
    </div>}
  </section>;
}
