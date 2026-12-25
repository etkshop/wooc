"use client";

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { createLatestRequestGuard } from "../customerProfileRequests";

type Filters = { query: string; dateFrom: string; dateTo: string; organizationId: string; currency: string; vatRate: string };
type Source = { reference: string; ordinal: number; dateUtc: number; organizationName: string | null; quantity: string | null; priceMinor: number | null };
type Row = { key: string; name: string; article: string; manufacturer: string; unit: string; currency: string; vatRate: string; documentType: string; requiresReview: boolean; manualGroup: string|null; documentCount: number; observations: number; priceCount: number; minMinor: number | null; maxMinor: number | null; medianMinor: number | null; lastMinor: number | null; lastDateUtc: number | null; dynamics: {month: string; count: number; medianMinor: number}[]; sources: Source[]; demand: {month:string;requestCount:number;quantityMicros:number|null;knownQuantityLines:number;unknownQuantityLines:number}[]; requestedQuantityMicros:number|null; knownQuantityLines:number; unknownQuantityLines:number; seasonalityNote:string };
type Result = { rows: Row[]; total: number; skipped: number; note: string };
type AiReport = { model:string; cached:boolean; report:{summary:string;hypotheses:string[];recommendations:string[];limitations:string[]} };
type Organization = { id: number; name: string | null; inn: string };
const EMPTY: Filters = {query:"",dateFrom:"",dateTo:"",organizationId:"",currency:"",vatRate:""};
const PAGE=50;
const types: Record<string,string> = {payment_invoice:"Счета",request:"Заявки",commercial_offer:"КП"};
const money=(value:number|null,code:string)=>value==null?"—":(value/100).toLocaleString("ru-RU",{minimumFractionDigits:2,maximumFractionDigits:2})+" "+code;
const quantity=(v:number|null)=>v==null?"—":(v/1_000_000).toLocaleString("ru-RU",{maximumFractionDigits:6});
const date=(v:number|null)=>v && v>0?new Date(v*1000).toLocaleDateString("ru-RU",{timeZone:"UTC"}):"—";
const input="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs";
const button="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)] disabled:opacity-50";

export default function EquipmentPanel({organizations,onOpenSource}:{organizations:Organization[];onOpenSource:(reference:string)=>void}) {
  const [draft,setDraft]=useState<Filters>(EMPTY);
  const [filter,setFilter]=useState<Filters>(EMPTY);
  const [offset,setOffset]=useState(0);
  const [revision,setRevision]=useState(0);
  const [data,setData]=useState<Result|null>(null);
  const [loading,setLoading]=useState(false);
  const [searched,setSearched]=useState(false);
  const [advanced,setAdvanced]=useState(false);
  const [error,setError]=useState("");
  const [selected,setSelected]=useState<string|null>(null);
  const guard=useRef(createLatestRequestGuard());
  const aiGuard=useRef(createLatestRequestGuard());
  const aiPending=useRef(false);
  const [aiBusy,setAiBusy]=useState(false);
  const [aiError,setAiError]=useState("");
  const [aiReport,setAiReport]=useState<AiReport|null>(null);
  const runAi=async()=>{
    if(aiPending.current)return;
    aiPending.current=true;setAiBusy(true);setAiError("");setAiReport(null);
    const token=aiGuard.current.begin();
    try{
      const report=await invoke<AiReport>("equipment_ai_report",{filter:{...filter,organizationId:filter.organizationId?Number(filter.organizationId):null,offset,limit:6}});
      if(aiGuard.current.isCurrent(token))setAiReport(report);
    }catch(cause){if(aiGuard.current.isCurrent(token))setAiError(String(cause));}
    finally{aiPending.current=false;if(mounted.current)setAiBusy(false);}
  };
  const [groupDraft,setGroupDraft]=useState("");
  const [groupBusy,setGroupBusy]=useState(false);
  const groupPending=useRef(false);
  const mounted=useRef(false);
  useEffect(()=>{mounted.current=true;return()=>{mounted.current=false;};},[]);
  const saveGroup=async(row:Row,group:string|null)=>{
    if(groupPending.current)return;
    groupPending.current=true;setGroupBusy(true);setError("");
    try{
      await invoke("equipment_set_group",{key:row.key,group});
      if(mounted.current)setRevision(v=>v+1);
    }catch(cause){if(mounted.current)setError(String(cause));}
    finally{groupPending.current=false;if(mounted.current)setGroupBusy(false);}
  };
  useEffect(()=>{
    if(!searched)return;
    const request=guard.current.begin();
    setLoading(true);setError("");setData(null);setSelected(null);aiGuard.current.cancel();setAiError("");setAiReport(null);
    void invoke<Result>("equipment_list",{filter:{...filter,organizationId:filter.organizationId?Number(filter.organizationId):null,offset,limit:PAGE}})
      .then(result=>{if(guard.current.isCurrent(request))setData(result);})
      .catch(cause=>{if(guard.current.isCurrent(request))setError(String(cause));})
      .finally(()=>{if(guard.current.isCurrent(request))setLoading(false);});
    return ()=>{guard.current.cancel();aiGuard.current.cancel();};
  },[filter,offset,revision,searched]);
  const change=(key:keyof Filters,value:string)=>setDraft(old=>({...old,[key]:value}));
  return <section className="flex min-h-0 flex-1 flex-col" aria-label="Оборудование и цены">
    <header className="shrink-0 border-b border-[var(--border)] bg-[var(--surface)] p-3"><div className="mx-auto max-w-5xl"><h1 className="text-base font-semibold">История оборудования</h1><p className="mt-1 text-xs text-[var(--muted)]">Найди товар, чтобы узнать, кому его предлагали, по какой цене и когда запрашивали.</p>
    <form className="mt-3 flex flex-wrap items-center gap-2" onSubmit={e=>{e.preventDefault();setSearched(true);setOffset(0);setFilter({...draft});}}>
      <input className={input+" min-w-48 flex-1"} aria-label="Поиск оборудования" placeholder="Название, артикул, производитель" value={draft.query} onChange={e=>change("query",e.target.value)}/>
      <button type="submit" className={button+" bg-[var(--selected)] font-medium"} disabled={loading}>Найти</button><button type="button" className={button} aria-expanded={advanced} onClick={()=>setAdvanced(v=>!v)}>Фильтры</button>
      {advanced&&<div className="flex w-full flex-wrap items-center gap-2"><label className="text-xs">С <input type="date" className={input} value={draft.dateFrom} onChange={e=>change("dateFrom",e.target.value)}/></label>
      <label className="text-xs">По <input type="date" className={input} value={draft.dateTo} onChange={e=>change("dateTo",e.target.value)}/></label>
      <select aria-label="Клиент" className={input+" max-w-48"} value={draft.organizationId} onChange={e=>change("organizationId",e.target.value)}><option value="">Все клиенты</option>{organizations.map(org=><option key={org.id} value={org.id}>{org.name??org.inn}</option>)}</select>
      <input aria-label="Валюта" placeholder="Валюта" className={input+" w-20"} maxLength={3} value={draft.currency} onChange={e=>change("currency",e.target.value.toUpperCase())}/>
      <input aria-label="Ставка НДС" placeholder="НДС, % " className={input+" w-20"} value={draft.vatRate} onChange={e=>change("vatRate",e.target.value)}/>
      </div>}
      {searched&&<><button type="button" className={button} onClick={()=>{setSearched(false);setDraft(EMPTY);setFilter({...EMPTY});setOffset(0);setData(null);setSelected(null);setError("");setLoading(false);setAiReport(null);}}>Сбросить</button>
      <button type="button" className={button} disabled={loading} onClick={()=>setRevision(v=>v+1)}>Обновить</button></>}
    </form></div></header>
    <div className="min-h-0 flex-1 overflow-y-auto p-3"><div className="mx-auto max-w-5xl">
      {!searched&&<div className="rounded-lg border border-[var(--border)] p-5 space-y-3"><h2 className="text-sm font-semibold">Что нужно узнать?</h2><p className="text-xs">Введите название или артикул, чтобы посмотреть прошлые предложения, динамику запросов и исходные документы.</p><button type="button" className={button} onClick={()=>{setSearched(true);setFilter({...EMPTY});setOffset(0);}}>Показать всю историю</button></div>}
      <p className="mb-2 text-xs text-[var(--muted)]">{data?.note??"История предложений по локальным документам. Не текущие цены и не закупочная стоимость."}</p>
      {loading&&<p role="status" className="text-xs">Загрузка оборудования…</p>}
      {error&&<p role="alert" className="text-xs text-[var(--error)]">{error}</p>}
      {data&&<><p className="mb-2 text-xs text-[var(--muted)]">Позиций: {data.total} · исключено служебных или пустых строк: {data.skipped}</p>
      <details className="mb-3 rounded border border-[var(--border)] bg-[var(--surface)] p-2 text-xs"><summary className="cursor-pointer font-medium">AI-анализ результатов</summary>
        <div className="flex flex-wrap items-center justify-between gap-2"><span className="font-medium">Рекомендации по оборудованию</span><button type="button" className={button} disabled={aiBusy||!data.rows.length} onClick={()=>void runAi()}>{aiBusy?"Анализ…":"AI-рекомендации"}</button></div>
        <p className="mt-1 text-[var(--muted)]">До шести позиций текущей страницы и их агрегаты передаются Zveno.ai только по кнопке. Только разрешённая бесплатная модель.</p>
        {aiError&&<p role="alert" className="mt-1 text-[var(--error)]">{aiError}</p>}
        {aiReport&&<div className="mt-2 space-y-2">
          <p className="text-[var(--muted)]">{aiReport.model}{aiReport.cached?" · из кеша":""} · Требуется проверка</p>
          <p className="break-words">{aiReport.report.summary}</p>
          {([["Гипотезы",aiReport.report.hypotheses],["Рекомендации",aiReport.report.recommendations],["Ограничения",aiReport.report.limitations]] as const).map(([label,lines])=><div key={label}><h3 className="font-medium">{label}</h3><ul className="list-disc space-y-1 pl-4">{lines.map((line,i)=><li className="break-words" key={i}>{line}</li>)}</ul></div>)}
        </div>}
      </details>
      <div className="divide-y divide-[var(--border)] rounded-lg border border-[var(--border)] overflow-hidden">{data.rows.map(row=><article key={row.key} className={`bg-[var(--surface)] px-3 py-2 text-xs ${selected===row.key?"bg-[var(--selected)]":""}`}>
        <button type="button" className="flex w-full items-start justify-between gap-2 text-left" aria-expanded={selected===row.key} onClick={()=>{setGroupDraft(row.manualGroup??"");setSelected(old=>old===row.key?null:row.key);}}>
          <span className="min-w-0"><span className="block break-words font-medium">{row.name}</span><span className="text-[var(--muted)]">{[row.article,row.manufacturer,row.unit,types[row.documentType],row.vatRate&&"НДС "+row.vatRate].filter(Boolean).join(" · ")}</span></span>
          <span className="shrink-0 text-right"><strong>{row.priceCount?money(row.lastMinor,row.currency):row.documentCount+" заяв./док."}</strong><span className="ml-2 text-[var(--muted)]">{selected===row.key?"▾":"›"}</span></span>
        </button>
        {row.manualGroup&&<p className="mt-1 text-[var(--muted)]">Ручная группа: {row.manualGroup}</p>}
        {selected===row.key&&row.requiresReview&&<p className="mt-1 text-[var(--muted)]">Неполная идентификация; не объединено с другими исполнениями.</p>}
        {selected===row.key&&row.priceCount>0&&<div className="mt-2 grid grid-cols-2 gap-2 md:grid-cols-4">{[["Последняя",row.lastMinor],["Минимум",row.minMinor],["Медиана",row.medianMinor],["Максимум",row.maxMinor]].map(([label,value])=><div key={String(label)}><span className="block text-[var(--muted)]">{label}</span><strong>{money(value as number|null,row.currency)}</strong></div>)}</div>}
        {selected===row.key&&row.documentType==="request"&&<div className="mt-2 grid grid-cols-2 gap-2 md:grid-cols-3">
          <div><span className="block text-[var(--muted)]">Заявки</span><strong>{row.documentCount}</strong></div>
          <div><span className="block text-[var(--muted)]">Запрошено (с известным количеством и датой)</span><strong>{quantity(row.requestedQuantityMicros)} {row.unit}</strong></div>
          <div><span className="block text-[var(--muted)]">Строки без точного количества (с датой)</span><strong>{row.unknownQuantityLines}</strong></div>
        </div>}
        {selected===row.key&&<div className="mt-3 space-y-2 border-t border-[var(--border)] pt-2">
          <div className="flex flex-wrap items-center gap-2">
            <label className="flex min-w-48 flex-1 items-center gap-2">Группа <input className={input+" min-w-0 flex-1"} maxLength={120} value={groupDraft} disabled={groupBusy} onChange={e=>setGroupDraft(e.target.value)} placeholder="Общее название оборудования"/></label>
            <button type="button" className={button} disabled={groupBusy||!groupDraft.trim()} onClick={()=>void saveGroup(row,groupDraft)}>Сохранить</button>
            {row.manualGroup&&<button type="button" className={button} disabled={groupBusy} onClick={()=>void saveGroup(row,null)}>Удалить связь</button>}
            <p className="w-full text-[var(--muted)]">Одинаковое название группы связывает позиции для поиска. Цены, валюты, НДС и единицы не объединяются.</p>
          </div>
          {row.dynamics.length>0&&<div><h3 className="mb-1 font-medium">Медиана по месяцам</h3><div className="flex flex-wrap gap-2">{row.dynamics.map(m=><span key={m.month} className="rounded border border-[var(--border)] px-2 py-1">{m.month}: {money(m.medianMinor,row.currency)} ({m.count})</span>)}</div></div>}
          {row.demand.length>0&&<div>
            <h3 className="mb-1 font-medium">Динамика спроса</h3>
            <div className="space-y-1">{row.demand.map(m=><div key={m.month} className="flex items-center gap-2">
              <span className="w-16 shrink-0">{m.month}</span>
              <div className="h-2 flex-1 overflow-hidden rounded bg-[var(--border)]"><div className="h-full rounded bg-[var(--accent)]" style={{width:Math.max(3,100*m.requestCount/Math.max(1,...row.demand.map(d=>d.requestCount)))+"%"}}/></div>
              <span className="w-28 shrink-0 text-right">{m.requestCount} заяв. · {quantity(m.quantityMicros)} {row.unit}</span>
            </div>)}</div>
            <p className="mt-1 text-[var(--muted)]">{row.seasonalityNote}</p>
          </div>}
          <h3 className="font-medium">Источники ({row.sources.length} из {row.observations})</h3>
          {row.sources.map((source,index)=><button type="button" key={source.reference+":"+source.ordinal+":"+index} className="block w-full rounded border border-[var(--border)] p-2 text-left hover:bg-[var(--hover)]" onClick={()=>onOpenSource(source.reference)}>{date(source.dateUtc)} · {source.organizationName??"Клиент не определён"} · {source.quantity??"—"} {row.unit} · {money(source.priceMinor,row.currency)} <span className="text-[var(--accent)]">Открыть источник ›</span></button>)}
        </div>}
      </article>)}</div>
      {!data.rows.length&&<p className="text-xs text-[var(--muted)]">Нет подходящих позиций.</p>}
      <div className="mt-3 flex items-center justify-between"><button type="button" className={button} disabled={offset===0||loading} onClick={()=>setOffset(v=>Math.max(0,v-PAGE))}>Назад</button><span className="text-xs">{data.total?offset+1:0}–{Math.min(offset+PAGE,data.total)} / {data.total}</span><button type="button" className={button} disabled={offset+PAGE>=data.total||loading} onClick={()=>setOffset(v=>v+PAGE)}>Далее</button></div>
      </>}
    </div></div>
  </section>;
}
