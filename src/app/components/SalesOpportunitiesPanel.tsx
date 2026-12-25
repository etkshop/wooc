"use client";
import {useEffect,useState,useRef} from "react";
import {invoke} from "@tauri-apps/api/core";
import {RefreshCw,Users,TrendingUp,ChevronRight,Search,Globe,Sparkles,LayoutDashboard} from "lucide-react";
type Source={reference:string;date:string};
type Returning={organizationId:number;organizationName:string|null;managerName:string|null;lastDate:string;intervalDays:number;elapsedDays:number;observations:number;sources:Source[]};
type Demand={name:string;article:string;manufacturer:string;current:number;previous:number;buyers:number;sources:Source[]};
type InsightPeriod={from:string;to:string;requests:number;products:number};
type Insights={periods:InsightPeriod[];comparable:boolean;seasonalComparable:boolean;newlyObserved:number|null;notObserved:number|null;changes:{name:string;article:string;manufacturer:string;current:number;previous:number;yearAgo:number|null;signal:string;sources:Source[]}[];concentration:{buyers:number;requests:number;topThreeRequests:number;top:{organizationId:number;name:string|null;requests:number;sources:Source[]}[]};coverage:{first:string|null;last:string|null}};
type Result={insights?:Insights;cached?:boolean;generatedAt:number;requestCount:number;returning:Returning[];demand:Demand[];period:{from:string;to:string;previousFrom:string;previousTo:string};limitations:string[]};
function Sources({sources,onOpenSource}:{sources:Source[];onOpenSource:(reference:string)=>void}){
  return <details className="mt-2 text-xs"><summary className="cursor-pointer text-[var(--muted)]">Основания ({sources.length})</summary><div className="mt-1 flex flex-wrap gap-1">{sources.map((source,i)=><button type="button" key={source.reference+"-"+i} onClick={()=>onOpenSource(source.reference)} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]">Запрос {source.date}<ChevronRight size={12}/></button>)}</div></details>;
}
export default function SalesOpportunitiesPanel({managerIds,onOpenSource}:{managerIds:number[];onOpenSource:(reference:string)=>void}){
  const [result,setResult]=useState<Result|null>(null);
  const [loading,setLoading]=useState(false);
  const [error,setError]=useState("");
  const [revision,setRevision]=useState(0);
  const [view,setView]=useState<"overview"|"returning"|"demand"|"buyers"|"public"|"strategy">("overview");
  const refreshRequested=useRef(false);
  const [visited,setVisited]=useState<string[]>([]);
  function chooseView(next:typeof view){setView(next);setVisited(old=>old.includes(next)?old:[...old,next]);}
  const scope=JSON.stringify(managerIds);
  useEffect(()=>{
    let active=true;setResult(null);setError("");setLoading(true);
    const force=refreshRequested.current;refreshRequested.current=false;
    void invoke<Result>("commercial_sales_opportunities",{managerIds:JSON.parse(scope),force}).then(data=>{if(active)setResult(data);}).catch(cause=>{if(active)setError(String(cause));}).finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[scope,revision]);
  const views=[{id:"overview",label:"Обзор",Icon:LayoutDashboard},{id:"returning",label:"Вернуть клиентов",Icon:Users},{id:"demand",label:"Спрос",Icon:TrendingUp},{id:"buyers",label:"Подбор покупателей",Icon:Search},{id:"public",label:"Новые клиенты и тендеры",Icon:Globe},{id:"strategy",label:"AI-план",Icon:Sparkles}] as const;
  return <div className="flex min-h-0 min-w-0 flex-1 flex-col text-xs"><div className="shrink-0 border-b border-[var(--border)] bg-[var(--surface)] px-4 pt-3 pb-2">
    <header className="flex flex-wrap items-start justify-between gap-2"><div><h1 className="text-lg font-semibold">Развитие продаж</h1><p className="mt-1 text-[var(--muted)]">Возможности для твоей рабочей области. Не обязательные задачи.</p></div><button type="button" disabled={loading} onClick={()=>{refreshRequested.current=true;setRevision(v=>v+1);}} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 hover:bg-[var(--hover)] disabled:opacity-50"><RefreshCw size={14}/>Обновить</button></header>
    <nav aria-label="Инструменты развития продаж" className="mt-3 flex flex-wrap gap-1">{views.map(({id,label,Icon})=><button type="button" key={id} aria-pressed={view===id} onClick={()=>chooseView(id)} className={`flex items-center gap-1.5 rounded px-2.5 py-1.5 ${view===id?"bg-[var(--selected)] font-semibold":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Icon size={14}/>{label}</button>)}</nav></div>
    <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3"><div className="mx-auto max-w-5xl space-y-3">
    {!managerIds.length&&<p className="rounded border border-[var(--border)] p-3">Выберите менеджеров своей рабочей области в разделе «Клиенты».</p>}
    {(view==="overview"||view==="returning"||view==="demand"||view==="strategy")&&loading&&<p role="status" className="text-[var(--muted)]">Анализ локальной коммерческой памяти…</p>}
    {(view==="overview"||view==="returning"||view==="demand"||view==="strategy")&&error&&<div role="alert" className="rounded-lg border border-[var(--border)] p-4 space-y-2"><h2 className="text-sm font-semibold">Не удалось загрузить рекомендации</h2><p className="text-[var(--muted)]">{/database is locked|database is busy/i.test(error)?"База занята фоновой обработкой. Повторите загрузку.":error}</p><button type="button" disabled={loading} onClick={()=>setRevision(v=>v+1)} className="rounded border border-[var(--border)] px-3 py-1.5 hover:bg-[var(--hover)]">Повторить</button></div>}
    <div hidden={view!=="public"}>{view==="public"||visited.includes("public")?<PublicOpportunities key={"public-"+scope}/>:null}</div>
    <div hidden={view!=="buyers"}>{view==="buyers"||visited.includes("buyers")?<ProductBuyers key={scope} managerIds={managerIds} onOpenSource={onOpenSource}/>:null}</div>
    {result&&<>
      {(view==="overview"||view==="returning"||view==="demand")&&<p className="text-[var(--muted)]">Подборка от {new Date(result.generatedAt*1000).toLocaleString("ru-RU")} · {result.cached?"Сохранённая":"Обновлённая"} · фоновая подготовка раз в 14 дней при работе приложения.</p>}
      <div hidden={view!=="strategy"}>{visited.includes("strategy")&&<SalesStrategy key={scope+"-"+result.generatedAt} managerIds={managerIds} onOpenSource={onOpenSource}/>}</div>
      {view==="overview"&&<>
      <div className="grid gap-2 sm:grid-cols-3">{([{label:"Клиенты для повторного контакта",n:result.returning.length,view:"returning"},{label:"Сигналы роста спроса",n:result.demand.length,view:"demand"},{label:"Запросов в истории",n:result.requestCount,view:"demand"}] as const).map(item=><button type="button" key={item.label} onClick={()=>chooseView(item.view)} className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 text-left hover:bg-[var(--hover)]"><p className="text-[var(--muted)]">{item.label}</p><div className="flex items-center justify-between"><strong className="text-xl tabular-nums">{item.n}</strong><ChevronRight size={14}/></div></button>)}</div>
      <section className="rounded-lg border border-[var(--border)] p-3 space-y-2"><h2 className="text-sm font-semibold">Что можно сделать сейчас</h2>{result.returning.slice(0,3).map(row=><div key={row.organizationId} className="flex items-center gap-2 border-t border-[var(--border)] pt-2"><div className="min-w-0 flex-1"><strong className="block truncate">{row.organizationName??"Организация"}</strong><p className="text-[var(--muted)]">Последний запрос {row.elapsedDays} дн. назад · обычный интервал {row.intervalDays} дн.</p></div><button type="button" onClick={()=>chooseView("returning")} className="shrink-0 text-[var(--accent)] hover:underline">Изучить</button></div>)}{result.demand.slice(0,2).map(row=><div key={JSON.stringify([row.name,row.article,row.manufacturer])} className="flex items-center gap-2 border-t border-[var(--border)] pt-2"><div className="min-w-0 flex-1"><strong className="block truncate">{row.name}</strong><p className="text-[var(--muted)]">Число запросов: {row.previous} → {row.current}</p></div><button type="button" onClick={()=>chooseView("demand")} className="shrink-0 text-[var(--accent)] hover:underline">Изучить</button></div>)}{!result.returning.length&&!result.demand.length&&<p className="text-[var(--muted)]">Достаточно обоснованных сигналов пока нет. Можно вручную подобрать покупателей или изучить новые возможности.</p>}</section>
      </>}
      {view==="returning"&&<section className="space-y-2"><h2 className="flex items-center gap-2 text-sm font-semibold"><Users size={16}/>Возвращение клиентов</h2>{!result.returning.length&&<p className="rounded border border-[var(--border)] p-3 text-[var(--muted)]">Недостаточно регулярных подтверждённых обращений для рекомендаций.</p>}{result.returning.map(row=><article key={row.organizationId} className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3"><h3 className="font-medium">{row.organizationName??"Название требует проверки"}</h3><p className="mt-1">Рассмотреть повторный контакт: клиент не обращался {row.elapsedDays} дн. при обычном интервале около {row.intervalDays} дн.</p><p className="mt-1 text-[var(--muted)]">Последний запрос: {row.lastDate} · {row.observations} дней с запросами · {row.managerName??""}</p><Sources sources={row.sources} onOpenSource={onOpenSource}/></article>)}</section>}
      {view==="demand"&&<><section className="space-y-2"><h2 className="flex items-center gap-2 text-sm font-semibold"><TrendingUp size={16}/>Изменение спроса</h2><p className="text-[var(--muted)]">{result.period.from} — {result.period.to} против {result.period.previousFrom} — {result.period.previousTo}</p>{!result.demand.length&&<p className="rounded border border-[var(--border)] p-3 text-[var(--muted)]">Нет устойчивых сигналов роста при выбранных критериях.</p>}{result.demand.map(row=><article key={JSON.stringify([row.name,row.article,row.manufacturer])} className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3"><div className="flex justify-between gap-2"><h3 className="font-medium">{row.name}{row.article?" · "+row.article:""}{row.manufacturer?" · "+row.manufacturer:""}</h3><strong className="shrink-0 text-[var(--success)]">{row.previous} → {row.current}</strong></div><p className="mt-1">Запросы от {row.buyers} организаций. Изучить потребность и возможность предложения.</p><Sources sources={row.sources} onOpenSource={onOpenSource}/></article>)}</section>
      {result.insights&&<DemandInsights data={result.insights} onOpenSource={onOpenSource}/>}</> }
      {(view==="overview"||view==="returning"||view==="demand")&&<details className="text-[var(--muted)]"><summary className="cursor-pointer">Как рассчитаны рекомендации</summary>{result.limitations.map(item=><p key={item} className="mt-1">{item}</p>)}<p className="mt-1">Локальные расчёты; внешняя AI-модель не вызывается. Никаких автоматических писем.</p></details>}
    </>}
  </div></div></div>;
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

type PublicCandidate={name:string;inn:string|null;region:string;sourceUrl:string;evidence:string|null;sourceDate:string|null;number:string|null;deadline:string|null;payment:string|null;delivery:string|null;requirements:string|null;uncertainty:string|null};
function PublicOpportunities(){
  const [kind,setKind]=useState<"clients"|"tenders">("clients");
  const [regions,setRegions]=useState<string[]>([]);
  const [region,setRegion]=useState("");
  const [query,setQuery]=useState("");
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const [data,setData]=useState<{candidates:PublicCandidate[];cached:boolean;model:string;checkedAt:number;limitations:string[]}|null>(null);
  useEffect(()=>{let active=true;void invoke<string[]>("commercial_public_regions").then(rows=>{if(active)setRegions(rows);}).catch(e=>{if(active)setError(String(e));});return()=>{active=false;};},[]);
  const search=async()=>{if(busy||!region||!query.trim())return;setBusy(true);setError("");setData(null);try{const next=await invoke<NonNullable<typeof data>>("commercial_public_search",{kind,query:query.trim(),region});setData(next);}catch(e){setError(String(e));}finally{setBusy(false);}};
  return <section className="space-y-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3"><h2 className="text-sm font-semibold">Новые коммерческие возможности</h2><div className="flex gap-2">{([["clients","Новые клиенты"],["tenders","Тендеры"]] as const).map(([id,label])=><button type="button" disabled={busy} key={id} aria-pressed={kind===id} onClick={()=>{setKind(id);setData(null);setError("");}} className={`rounded px-3 py-1.5 ${kind===id?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}>{label}</button>)}</div>
  <p className="text-[var(--muted)]">Внешний поиск Zveno. Может расходовать платный лимит. Вводите только публичное название товара, без данных переписки.</p>
  <form className="flex flex-wrap gap-2" onSubmit={e=>{e.preventDefault();void search();}}><input disabled={busy} aria-label="Публичное название оборудования" value={query} maxLength={180} onChange={e=>{setQuery(e.target.value);setData(null);}} placeholder="Крановые контроллеры" className="min-w-32 flex-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5"/><select disabled={busy} aria-label="Закреплённый регион" value={region} onChange={e=>{setRegion(e.target.value);setData(null);}} className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5"><option value="">Регион</option>{regions.map(r=><option key={r}>{r}</option>)}</select><button disabled={busy||!region||!query.trim()} type="submit" className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-50">{busy?"Поиск…":"Найти в интернете"}</button></form>
  {!regions.length&&<p className="text-[var(--muted)]">Назначьте однозначные правила территории в разделе «Клиенты».</p>}
  {error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
  {data&&<div className="space-y-2"><p className="text-[var(--muted)]">Внешние кандидаты · {new Date(data.checkedAt*1000).toLocaleString("ru-RU")} · {data.cached?"из кеша":"результат поиска"}</p>{!data.candidates.length&&<p>Нет кандидатов с подходящими источниками и регионом.</p>}{data.candidates.map((row,i)=><article key={row.sourceUrl+"-"+i} className="rounded border border-[var(--border)] p-3 space-y-1"><h3 className="font-medium">{row.name}</h3><p className="text-[var(--muted)]">{row.region} · {row.inn?"ИНН "+row.inn+" (проверить)":"ИНН не подтверждён"}{row.number?" · №"+row.number:""}</p><p>{row.evidence??"Свидетельство требует проверки"}</p>{kind==="tenders"&&<><p>Срок подачи: {row.deadline??"Не установлен"}</p><p>Оплата: {row.payment??"Не установлена"}</p><p>Поставка: {row.delivery??"Не установлена"}</p><p>Требования: {row.requirements??"Не установлены"}</p></>}<p className="text-[var(--muted)]">{row.uncertainty??"Не подтверждённая потребность или пригодность"}</p><label className="block text-[var(--muted)]">Источник {row.sourceDate??"(дата неизвестна)"}<input readOnly value={row.sourceUrl} aria-label="URL первоисточника" onFocus={e=>e.target.select()} className="block w-full rounded border border-[var(--border)] bg-[var(--input)] px-1 py-1"/></label><button type="button" onClick={()=>void navigator.clipboard.writeText(row.sourceUrl).catch(()=>setError("Не удалось скопировать ссылку; выделите её вручную."))} className="text-[var(--accent)] hover:underline">Копировать ссылку</button></article>)}{data.limitations.map(item=><p key={item} className="text-[var(--muted)]">{item}</p>)}</div>}
  </section>;
}

function DemandInsights({data,onOpenSource}:{data:Insights;onOpenSource:(reference:string)=>void}){
  const max=Math.max(1,...data.periods.map(p=>p.requests));
  const labels=["Последние 28 дней","Предыдущие 28 дней","52 недели назад"];
  const concentration=data.concentration;
  const share=concentration.requests?Math.round(concentration.topThreeRequests/concentration.requests*100):0;
  const signals:Record<string,string>={increase:"Рост запросов",decrease:"Снижение запросов",newly_observed:"Появился в выборке",not_observed:"Не наблюдался в текущем периоде"};
  return <section className="space-y-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
    <h2 className="text-sm font-semibold">Динамика спроса и ассортимента</h2>
    <p className="text-[var(--muted)]">Уникальные письма с подтверждёнными запросами. Полные 28-дневные периоды с одинаковым составом дней недели (UTC).</p>
    {data.periods.map((period,i)=><div key={period.from} className="space-y-1"><div className="flex flex-wrap justify-between gap-1"><span>{labels[i]} · {period.from} — {period.to}</span><strong>{i===2&&!data.seasonalComparable?"Недостаточно данных":i===1&&!data.comparable?"Недостаточно данных":period.requests+" запросов"}</strong></div>{(i===0||i===1&&data.comparable||i===2&&data.seasonalComparable)&&<><div className="h-2 overflow-hidden rounded bg-[var(--hover)]"><div className="h-full rounded bg-[var(--accent)]" style={{width:period.requests/max*100+"%"}}/></div><p className="text-[var(--muted)]">Различных распознанных позиций: {period.products}</p></>}</div>)}
    {!data.comparable&&<p className="text-[var(--muted)]">Недостаточно наблюдений для вывода об изменении спроса.</p>}
    {data.comparable&&<div className="flex flex-wrap gap-3"><span>Появились в выборке: <strong>{data.newlyObserved}</strong></span><span>Не наблюдались сейчас: <strong>{data.notObserved}</strong></span></div>}
    {data.seasonalComparable&&<p className="text-[var(--muted)]">Сравнение с 52 неделями ранее — ориентир, не доказательство сезонности. Праздники, пропуски архива и структура клиентов могут влиять на результат.</p>}
    {data.changes.map(row=><article key={JSON.stringify([row.name,row.article,row.manufacturer])} className="border-t border-[var(--border)] pt-2"><div className="flex flex-wrap justify-between gap-1"><strong>{[row.name,row.article,row.manufacturer].filter(Boolean).join(" · ")}</strong><span>{row.previous} → {row.current}</span></div><p>{signals[row.signal]??"Изменение"}{row.yearAgo!=null?" · год назад: "+row.yearAgo:""}</p><p className="text-[var(--muted)]">Проверить актуальную потребность; отсутствие запроса не означает отсутствие спроса.</p><Sources sources={row.sources} onOpenSource={onOpenSource}/></article>)}
    <h3 className="border-t border-[var(--border)] pt-3 font-semibold">Концентрация покупателей</h3>
    {concentration.requests?<><p>На три наиболее активные организации приходится <strong>{share}%</strong> запросов ({concentration.topThreeRequests} из {concentration.requests}). Всего организаций: {concentration.buyers}.</p>{concentration.top.map(row=><div key={row.organizationId} className="border-t border-[var(--border)] pt-1"><div className="flex justify-between gap-2"><span>{row.name??"Организация"}</span><strong>{row.requests}</strong></div><Sources sources={row.sources} onOpenSource={onOpenSource}/></div>)}</>:<p className="text-[var(--muted)]">Нет подтверждённых запросов за период.</p>}
    <p className="text-[var(--muted)]">История наблюдений: {data.coverage.first??"—"} — {data.coverage.last??"—"}. Полнота архива не установлена. Запросы не равны закупкам, выручке или конверсии.</p>
  </section>;
}
