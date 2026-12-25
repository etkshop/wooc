"use client";
import {useEffect,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {RefreshCw,Users,TrendingUp,ChevronRight} from "lucide-react";
type Source={reference:string;date:string};
type Returning={organizationId:number;organizationName:string|null;managerName:string|null;lastDate:string;intervalDays:number;elapsedDays:number;observations:number;sources:Source[]};
type Demand={name:string;article:string;manufacturer:string;current:number;previous:number;buyers:number;sources:Source[]};
type Result={cached?:boolean;generatedAt:number;requestCount:number;returning:Returning[];demand:Demand[];period:{from:string;to:string;previousFrom:string;previousTo:string};limitations:string[]};
function Sources({sources,onOpenSource}:{sources:Source[];onOpenSource:(reference:string)=>void}){
  return <details className="mt-2 text-xs"><summary className="cursor-pointer text-[var(--muted)]">Основания ({sources.length})</summary><div className="mt-1 flex flex-wrap gap-1">{sources.map((source,i)=><button type="button" key={source.reference+"-"+i} onClick={()=>onOpenSource(source.reference)} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]">Запрос {source.date}<ChevronRight size={12}/></button>)}</div></details>;
}
export default function SalesOpportunitiesPanel({managerIds,onOpenSource}:{managerIds:number[];onOpenSource:(reference:string)=>void}){
  const [result,setResult]=useState<Result|null>(null);
  const [loading,setLoading]=useState(false);
  const [error,setError]=useState("");
  const [revision,setRevision]=useState(0);
  const scope=JSON.stringify(managerIds);
  useEffect(()=>{
    let active=true;setResult(null);setError("");setLoading(true);
    void invoke<Result>("commercial_sales_opportunities",{managerIds:JSON.parse(scope),force:revision>0}).then(data=>{if(active)setResult(data);}).catch(cause=>{if(active)setError(String(cause));}).finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[scope,revision]);
  return <div className="min-h-0 flex-1 overflow-y-auto p-4 text-xs"><div className="mx-auto max-w-5xl space-y-4">
    <header className="flex flex-wrap items-start justify-between gap-2"><div><h1 className="text-lg font-semibold">Развитие продаж</h1><p className="mt-1 text-[var(--muted)]">Возможности для твоей рабочей области. Не обязательные задачи.</p></div><button type="button" disabled={loading} onClick={()=>setRevision(v=>v+1)} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 hover:bg-[var(--hover)] disabled:opacity-50"><RefreshCw size={14}/>Обновить</button></header>
    {!managerIds.length&&<p className="rounded border border-[var(--border)] p-3">Выберите менеджеров своей рабочей области в разделе «Клиенты».</p>}
    {loading&&<p role="status" className="text-[var(--muted)]">Анализ локальной коммерческой памяти…</p>}
    {error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
    <ProductBuyers key={scope} managerIds={managerIds} onOpenSource={onOpenSource}/>
    {result&&<>
      <p className="text-[var(--muted)]">Подборка от {new Date(result.generatedAt*1000).toLocaleString("ru-RU")} · {result.cached?"Сохранённая":"Обновлённая"} · фоновая подготовка раз в 14 дней при работе приложения.</p>
      <SalesStrategy key={scope+"-"+result.generatedAt} managerIds={managerIds} onOpenSource={onOpenSource}/>
      <div className="grid gap-2 sm:grid-cols-3">{[["Клиенты для повторного контакта",result.returning.length],["Рост числа запросов",result.demand.length],["Запросов в истории",result.requestCount]].map(([label,n])=><div key={label} className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3"><p className="text-[var(--muted)]">{label}</p><strong className="text-xl tabular-nums">{n}</strong></div>)}</div>
      <section className="space-y-2"><h2 className="flex items-center gap-2 text-sm font-semibold"><Users size={16}/>Возвращение клиентов</h2>{!result.returning.length&&<p className="rounded border border-[var(--border)] p-3 text-[var(--muted)]">Недостаточно регулярных подтверждённых обращений для рекомендаций.</p>}{result.returning.map(row=><article key={row.organizationId} className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3"><h3 className="font-medium">{row.organizationName??"Название требует проверки"}</h3><p className="mt-1">Рассмотреть повторный контакт: клиент не обращался {row.elapsedDays} дн. при обычном интервале около {row.intervalDays} дн.</p><p className="mt-1 text-[var(--muted)]">Последний запрос: {row.lastDate} · {row.observations} дней с запросами · {row.managerName??""}</p><Sources sources={row.sources} onOpenSource={onOpenSource}/></article>)}</section>
      <section className="space-y-2"><h2 className="flex items-center gap-2 text-sm font-semibold"><TrendingUp size={16}/>Изменение спроса</h2><p className="text-[var(--muted)]">{result.period.from} — {result.period.to} против {result.period.previousFrom} — {result.period.previousTo}</p>{!result.demand.length&&<p className="rounded border border-[var(--border)] p-3 text-[var(--muted)]">Нет устойчивых сигналов роста при выбранных критериях.</p>}{result.demand.map(row=><article key={JSON.stringify([row.name,row.article,row.manufacturer])} className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3"><div className="flex justify-between gap-2"><h3 className="font-medium">{row.name}{row.article?" · "+row.article:""}{row.manufacturer?" · "+row.manufacturer:""}</h3><strong className="shrink-0 text-[var(--success)]">{row.previous} → {row.current}</strong></div><p className="mt-1">Запросы от {row.buyers} организаций. Изучить потребность и возможность предложения.</p><Sources sources={row.sources} onOpenSource={onOpenSource}/></article>)}</section>
      <details className="text-[var(--muted)]"><summary className="cursor-pointer">Как рассчитаны рекомендации</summary>{result.limitations.map(item=><p key={item} className="mt-1">{item}</p>)}<p className="mt-1">Локальные расчёты; внешняя AI-модель не вызывается. Никаких автоматических писем.</p></details>
    </>}
  </div></div>;
}

type Buyer={organizationId:number;organizationName:string|null;managerName:string|null;lastDate:string;requests:number;reference:string};
type ProductGroup={name:string;article:string;manufacturer:string;buyerCount:number;buyers:Buyer[]};
function ProductBuyers({managerIds,onOpenSource}:{managerIds:number[];onOpenSource:(reference:string)=>void}){
  const [query,setQuery]=useState("");
  const [submitted,setSubmitted]=useState("");
  const [data,setData]=useState<{products:ProductGroup[];total:number;periodDays:number}|null>(null);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const [attempt,setAttempt]=useState(0);
  const scope=JSON.stringify(managerIds);
  useEffect(()=>{
    if(!submitted)return;
    let active=true;setBusy(true);setError("");setData(null);
    void invoke<{products:ProductGroup[];total:number;periodDays:number}>("commercial_product_buyers",{query:submitted,managerIds:JSON.parse(scope)}).then(next=>{if(active)setData(next);}).catch(e=>{if(active)setError(String(e));}).finally(()=>{if(active)setBusy(false);});
    return()=>{active=false;};
  },[submitted,scope,attempt]);
  return <section className="space-y-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
    <h2 className="text-sm font-semibold">Кому предложить оборудование?</h2>
    <p className="text-[var(--muted)]">Найти клиентов, ранее запрашивавших товар. Разные исполнения показаны отдельно.</p>
    <form className="flex gap-2" onSubmit={e=>{e.preventDefault();if(!query.trim()||busy)return;setSubmitted(query.trim());setAttempt(v=>v+1);}}><input aria-label="Название или артикул оборудования" maxLength={180} value={query} onChange={e=>setQuery(e.target.value)} placeholder="Например, ККТ-61А" className="min-w-0 flex-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5"/><button type="submit" disabled={busy||!query.trim()||!managerIds.length} className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-50">Подобрать</button></form>
    {busy&&<p role="status">Поиск в истории запросов…</p>}{error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
    {data&&<div className="space-y-2"><p className="text-[var(--muted)]">Поиск: {submitted} · последние {data.periodDays} дней · показано {data.products.length} из {data.total} вариантов</p>{!data.products.length&&<p>Подтверждённых запросов на такой товар не найдено.</p>}{data.products.map(product=><details key={JSON.stringify([product.name,product.article,product.manufacturer])} className="rounded border border-[var(--border)] p-2"><summary className="cursor-pointer font-medium">{[product.name,product.article,product.manufacturer].filter(Boolean).join(" · ")} — {product.buyerCount} организаций</summary><div className="mt-2 divide-y divide-[var(--border)]">{product.buyers.map(buyer=><div key={buyer.organizationId} className="space-y-1 py-2"><strong>{buyer.organizationName??"Название требует проверки"}</strong><p className="text-[var(--muted)]">{buyer.requests} писем с запросами · последний {buyer.lastDate} · {buyer.managerName??""}</p><button type="button" onClick={()=>onOpenSource(buyer.reference)} className="text-[var(--accent)] hover:underline">Открыть основание →</button></div>)}</div>{product.buyerCount>product.buyers.length&&<p className="text-[var(--muted)]">Первые {product.buyers.length} организаций</p>}</details>)}<p className="text-[var(--muted)]">Исторический интерес не доказывает текущую потребность или факт покупки. Отправки нет.</p></div>}
  </section>;
}

type Strategy={provider:string;model:string;cached:boolean;paidModelUsed:boolean;actions:{id:string;title:string|null;action:string;reason:string;sources:Source[]}[]};
function SalesStrategy({managerIds,onOpenSource}:{managerIds:number[];onOpenSource:(reference:string)=>void}){
  const [result,setResult]=useState<Strategy|null>(null);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const [attempt,setAttempt]=useState(0);
  const scope=JSON.stringify(managerIds);
  useEffect(()=>{
    if(!attempt)return;
    let active=true;setBusy(true);setError("");setResult(null);
    void invoke<Strategy>("commercial_sales_strategy",{managerIds:JSON.parse(scope),force:false}).then(value=>{if(active)setResult(value);}).catch(e=>{if(active)setError(String(e));}).finally(()=>{if(active)setBusy(false);});
    return()=>{active=false;};
  },[attempt,scope]);
  return <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 space-y-2"><div className="flex items-start justify-between gap-2"><div><h2 className="text-sm font-semibold">AI: план развития продаж</h2><p className="text-[var(--muted)]">Передаются только обезличенные числовые сигналы, без писем, названий клиентов и товаров.</p></div><button type="button" disabled={busy||!managerIds.length} onClick={()=>setAttempt(v=>v+1)} className="shrink-0 rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-50">{busy?"Анализ…":"Подобрать действия"}</button></div>{error&&<p role="alert" className="text-[var(--error)]">{error}</p>}{result&&<><p className="text-[var(--muted)]">{result.provider==="mock"?"Локальные правила":result.model} · {result.cached?"Из кеша":result.paidModelUsed?"Потенциально платный запрос":"Бесплатная модель"}</p>{result.actions.map(action=><article key={action.id} className="border-t border-[var(--border)] pt-2"><strong>{action.title??"Коммерческий сигнал"}</strong><p>{action.action}</p><p className="text-[var(--muted)]">{action.reason}</p><Sources sources={action.sources} onOpenSource={onOpenSource}/></article>)}<p className="text-[var(--muted)]">Предложения AI требуют проверки. Автоматической отправки нет.</p></>}</section>;
}
