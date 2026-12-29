"use client";

import {useCallback,useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {Search,Mail,Building2,UserRound,FileText,Sparkles,X,ChevronRight,History} from "lucide-react";
import {searchSourceLabel,type SearchDocumentSource} from "../searchSources";
import type {InboxCursor,MailAccount} from "../mailPages";
import {createLatestRequestGuard} from "../customerProfileRequests";
import {useDialogs} from "./Dialogs";

type SearchItem={account_key:string;login:string;header:{local_id?:number;folder?:string;validity?:number;uid?:number;subject?:string;sender?:string;date?:string;[key:string]:unknown}};
type Org={id:number;inn:string;name:string|null;city?:string|null;region?:string|null};
type Contact={id:number;email:string;name:string|null;position?:string|null;organization?:string|null};
type LocalPage={items:SearchItem[];next_cursor:InboxCursor|null;unindexed_bodies:number;crm_organizations:Org[];crm_contacts:Contact[];sources:SearchDocumentSource[]};
type AiResult={query:string;answer:string;interpreted:{query:string;explanation:string[];caveats:string[];filters:Record<string,unknown>};items:SearchItem[];crmOrganizations?:Org[];crmContacts?:Contact[];sources:SearchDocumentSource[];facts:string[];hypotheses:string[];caveats:string[];provider:string;model:string;cached:boolean;paidModelUsed:boolean};
type Result={query:string;items:SearchItem[];orgs:Org[];contacts:Contact[];sources:SearchDocumentSource[];cursor:InboxCursor|null;missing:number;ai?:AiResult};
type HistoryRow={id:number;query:string;createdAt:number;answer:string};
type Tab="all"|"mail"|"documents"|"clients";
const sourceKey=(s:SearchDocumentSource)=>JSON.stringify([s.accountKey,s.folder,s.validity,s.uid,s.attachmentId,s.extractionId,s.kind,s.locator]);
const mailKey=(m:SearchItem)=>JSON.stringify([m.account_key,m.header.folder,m.header.validity,m.header.uid]);
const unique=<T,>(items:T[],key:(item:T)=>string)=>Array.from(new Map(items.map(item=>[key(item),item])).values());
const tabClass=(active:boolean)=>"rounded px-2.5 py-1.5 text-xs "+(active?"bg-[var(--selected)] font-medium":"text-[var(--muted)] hover:bg-[var(--hover)]");

export default function AiSearchPanel({open,accounts,onClose,onOpenEmail,onOpenCrm,onOpenDocument}:{open:boolean;accounts:MailAccount[];onClose:()=>void;onOpenEmail:(login:string,header:SearchItem["header"])=>void;onOpenCrm:(target:{tab:"orgs"|"contacts";id:number})=>void;onOpenDocument:(login:string,header:SearchItem["header"],id:number)=>void}){
  const dialogs=useDialogs();
  const [query,setQuery]=useState("");
  const [mode,setMode]=useState<"local"|"ai">("local");
  const [tab,setTab]=useState<Tab>("all");
  const [loading,setLoading]=useState(false);
  const [error,setError]=useState("");
  const [result,setResult]=useState<Result|null>(null);
  const [history,setHistory]=useState<HistoryRow[]>([]);
  const [historyOpen,setHistoryOpen]=useState(false);
  const guard=useRef(createLatestRequestGuard());
  const pending=useRef(false);
  const input=useRef<HTMLInputElement>(null);
  const dialog=useRef<HTMLDialogElement>(null);
  const accountKey=JSON.stringify(accounts);
  const historyVersion=useRef(0);

  const loadHistory=useCallback(async()=>{
    const version=++historyVersion.current;
    try{const rows=await invoke<HistoryRow[]>("ai_search_history_list",{limit:20});if(version===historyVersion.current)setHistory(rows);}
    catch{if(version===historyVersion.current)setHistory([]);}
  },[]);
  useEffect(()=>{
    guard.current.cancel();pending.current=false;setLoading(false);setResult(null);setError("");setTab("all");
  },[accountKey]);
  useEffect(()=>{
    const el=dialog.current;
    if(open){if(el&&!el.open)el.showModal();input.current?.focus();}
    else{if(el?.open)el.close();guard.current.cancel();pending.current=false;setLoading(false);}
    return()=>{if(el?.open)el.close();guard.current.cancel();historyVersion.current++;pending.current=false;};
  },[open]);
  useEffect(()=>{if(open&&historyOpen)void loadHistory();},[open,historyOpen,loadHistory]);

  const runSearch=async(text=query,searchMode=mode,more=false)=>{
    const q=text.trim();
    if(!q||pending.current)return;
    const cursor=more&&searchMode==="local"&&result?.query===q?result.cursor:null;
    if(more&&!cursor)return;
    pending.current=true;const request=guard.current.begin();setLoading(true);setError("");setQuery(q);
    if(!more){setTab("all");setResult(null);}
    try{
      if(searchMode==="ai"){
        const found=await invoke<AiResult>("ai_search_mail",{accounts,query:q,limit:30});
        if(guard.current.isCurrent(request)){setResult({query:q,items:found.items,orgs:found.crmOrganizations??[],contacts:found.crmContacts??[],sources:found.sources,cursor:null,missing:0,ai:found});if(historyOpen)void loadHistory();}
      }else{
        const found=await invoke<LocalPage>("search_cache_page",{accounts,query:q,filters:null,cursor,limit:40});
        if(guard.current.isCurrent(request))setResult(old=>({query:q,items:unique([...(more&&old?old.items:[]),...found.items],mailKey),orgs:more&&old?old.orgs:found.crm_organizations??[],contacts:more&&old?old.contacts:found.crm_contacts??[],sources:unique([...(more&&old?old.sources:[]),...(found.sources??[])],sourceKey),cursor:found.next_cursor,missing:found.unindexed_bodies??0}));
      }
    }catch(cause){if(guard.current.isCurrent(request))setError(String(cause));}
    finally{if(guard.current.isCurrent(request)){pending.current=false;setLoading(false);}}
  };
  const changeMode=(value:"local"|"ai")=>{if(pending.current||mode===value)return;setMode(value);setResult(null);setError("");setTab("all");input.current?.focus();};
  const sourceMail=(source:SearchDocumentSource)=>result?.items.find(item=>item.account_key===source.accountKey&&item.header.folder===source.folder&&item.header.validity===source.validity&&item.header.uid===source.uid&&accounts.some(a=>JSON.stringify([a.host,a.port,a.login])===source.accountKey&&a.login===item.login));
  const openSource=(source:SearchDocumentSource)=>{
    const item=sourceMail(source);
    if(item&&Number.isSafeInteger(source.attachmentId)&&source.attachmentId>0)onOpenDocument(item.login,item.header,source.attachmentId);
    else if(item)onOpenEmail(item.login,item.header);
  };
  const deleteHistory=async(id:number)=>{try{await invoke("ai_search_history_delete",{id});await loadHistory();}catch(cause){setError(String(cause));}};
  const clearHistory=async()=>{if(!await dialogs.confirm({title:"Очистить историю AI-поиска?",message:"Сохранённые запросы и ответы будут удалены. Письма и документы останутся.",confirmLabel:"Очистить",danger:true}))return;try{await invoke("ai_search_history_clear");await loadHistory();}catch(cause){setError(String(cause));}};
  const clientCount=(result?.orgs.length??0)+(result?.contacts.length??0);
  const empty=result&&!result.items.length&&!result.sources.length&&!clientCount;
  const show=(value:Tab)=>tab==="all"||tab===value;
  const mailRef=(i:number)=>result?.ai&&i<8?`S${i+1}`:"";
  const docRef=(i:number)=>result?.ai&&i<12?`S${Math.min(result.items.length,8)+i+1}`:"";
  const orgRef=(i:number)=>result?.ai&&i<4?`S${Math.min(result.items.length,8)+Math.min(result.sources.length,12)+i+1}`:"";
  return <dialog ref={dialog} aria-labelledby="global-search-title" onCancel={e=>{e.preventDefault();onClose();}} className="m-auto h-[min(760px,85vh)] w-[min(760px,calc(100vw-32px))] max-w-none overflow-hidden rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--text)] shadow-2xl backdrop:bg-black/25">
    {open&&<div className="flex h-full min-h-0 flex-col text-xs">
      <header className="shrink-0 space-y-3 border-b border-[var(--border)] p-3">
        <div className="flex items-center gap-2"><Search size={18} className="text-[var(--muted)]"/><h2 id="global-search-title" className="mr-auto text-base font-semibold">Глобальный поиск</h2><button type="button" aria-label="История AI-запросов" aria-expanded={historyOpen} title="История AI-запросов" onClick={()=>setHistoryOpen(v=>!v)} className={tabClass(historyOpen)}><History size={16}/></button><button type="button" aria-label="Закрыть поиск" onClick={onClose} className={tabClass(false)}><X size={18}/></button></div>
        <div className="flex items-center gap-1"><button type="button" disabled={loading} aria-pressed={mode==="local"} onClick={()=>changeMode("local")} className={tabClass(mode==="local")}>Поиск</button><button type="button" disabled={loading} aria-pressed={mode==="ai"} onClick={()=>changeMode("ai")} className={tabClass(mode==="ai")+" inline-flex items-center gap-1"}><Sparkles size={14}/> AI-вопрос</button></div>
        <form className="flex gap-2" onSubmit={e=>{e.preventDefault();void runSearch();}}><input ref={input} aria-label="Поисковый запрос" value={query} onChange={e=>setQuery(e.target.value)} maxLength={2000} disabled={loading} placeholder={mode==="local"?"Номер счёта, артикул, название, email…":"Задайте вопрос о переписке или документах"} className="min-w-0 flex-1 rounded-lg border border-[var(--border)] bg-[var(--input)] px-3 py-2 text-sm"/><button type="submit" disabled={loading||!query.trim()} className="rounded-lg bg-[var(--accent)] px-3 py-2 font-medium text-[var(--on-accent)] disabled:opacity-50">{loading?"Поиск…":mode==="ai"?"Спросить AI":"Найти"}</button></form>
        <p className="text-[11px] text-[var(--muted)]">{mode==="local"?"Локальный поиск по всем подключённым ящикам и CRM. Без отправки данных в AI.":"AI может передавать ограниченные источники выбранному провайдеру согласно настройкам и лимитам."}</p>
        {result&&<div className="flex flex-wrap gap-1">{([["all","Все"],["mail",`Письма (${result.items.length})`],["documents",`Документы (${result.sources.length})`],["clients",`Клиенты (${clientCount})`]] as const).map(([id,label])=><button type="button" key={id} aria-pressed={tab===id} className={tabClass(tab===id)} onClick={()=>setTab(id)}>{label}</button>)}</div>}
      </header>
      <main className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3">
        {error&&<div role="alert" className="rounded border border-[var(--border)] p-3 text-[var(--error)]">{error}<button type="button" disabled={loading} onClick={()=>void runSearch()} className="ml-2 underline">Повторить</button></div>}
        {historyOpen&&<section className="rounded-lg border border-[var(--border)] p-2"><div className="flex items-center gap-2 pb-2"><h3 className="mr-auto font-medium">История AI-запросов</h3>{history.length>0&&<button type="button" disabled={loading} onClick={()=>void clearHistory()} className="text-[var(--muted)] hover:underline">Очистить</button>}</div>{!history.length&&<p className="text-[var(--muted)]">Нет сохранённых запросов.</p>}{history.map(row=><div key={row.id} className="flex items-center gap-2 border-t border-[var(--border)] py-1.5"><button type="button" disabled={loading} onClick={()=>{setMode("ai");setHistoryOpen(false);void runSearch(row.query,"ai");}} className="min-w-0 flex-1 truncate text-left hover:underline" title={row.answer}>{row.query}</button><button type="button" disabled={loading} aria-label={"Удалить "+row.query} onClick={()=>void deleteHistory(row.id)}><X size={12}/></button></div>)}</section>}
        {!result&&!loading&&!error&&<div className="mx-auto max-w-md space-y-3 py-8"><h3 className="text-sm font-semibold">Что нужно найти?</h3><p className="text-[var(--muted)]">{mode==="local"?"Введите номер документа, название компании или обозначение оборудования. Поиск покажет совпадения в письмах, распознанном тексте документов и CRM.":"Сформулируйте вопрос обычными словами. Ответ нужно сверить с источниками."}</p><div className="flex flex-wrap gap-1.5">{(mode==="local"?["ТЭ-80-М","Счёт","Коммерческое предложение"]:["Счета с вложениями за последние 7 дней","Когда писал клиенту?"]).map(example=><button type="button" key={example} onClick={()=>{setQuery(example);input.current?.focus();}} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]">{example}</button>)}</div></div>}
        {loading&&<p role="status" className="p-2 text-[var(--muted)]">Поиск по локальному архиву…{mode==="ai"?" и подготовка ответа":""}</p>}
        {result&&<>
          <p className="text-[11px] text-[var(--muted)]">Результаты по запросу «{result.query}» · {result.ai?"ограниченная AI-выборка":"загруженная выборка"}{result.cursor?" · есть ещё письма":""}</p>
          {result.missing>0&&<p className="rounded border border-[var(--border)] p-2 text-[var(--muted)]">Не все тела писем проиндексированы ({result.missing}). Поиск по содержимому может быть неполным.</p>}
          {result.ai&&<section className="space-y-2 rounded-lg border border-[var(--border)] p-3"><h3 className="font-semibold">Ответ AI</h3><p className="whitespace-pre-wrap break-words text-sm">{result.ai.answer}</p><p className="text-[10px] text-[var(--muted)]">{result.ai.provider} · {result.ai.model}{result.ai.cached?" · из кеша":""}{result.ai.paidModelUsed?" · платная модель":""}</p><details className="text-[11px]"><summary className="cursor-pointer">Факты, предположения и ограничения</summary>{([["facts","Факты"],["hypotheses","Предположения"],["caveats","Ограничения"]] as const).map(([key,title])=><div key={key} className="mt-2"><h4 className="font-medium">{title}</h4>{result.ai![key].map((line,i)=><p key={i} className="mt-1 text-[var(--muted)]">{line}</p>)}</div>)}{result.ai.interpreted.explanation.length>0&&<p className="mt-2 text-[var(--muted)]">Интерпретация: {result.ai.interpreted.explanation.join("; ")}</p>}</details></section>}
          {show("clients")&&clientCount>0&&<section className="overflow-hidden rounded-lg border border-[var(--border)]"><h3 className="bg-[var(--list)] px-3 py-2 font-medium">Клиенты</h3>{result.orgs.map((org,i)=><button type="button" key={"org"+org.id} onClick={()=>onOpenCrm({tab:"orgs",id:org.id})} className="flex w-full items-center gap-2 border-t border-[var(--border)] px-3 py-2 text-left hover:bg-[var(--hover)]"><Building2 size={16} className="shrink-0 text-[var(--muted)]"/><span className="min-w-0 flex-1"><strong className="block truncate">{orgRef(i)&&`[${orgRef(i)}] `}{org.name??"ИНН "+org.inn}</strong><span className="block truncate text-[11px] text-[var(--muted)]">{[org.inn,org.city,org.region].filter(Boolean).join(" · ")}</span></span><ChevronRight size={14}/></button>)}{result.contacts.map(contact=><button type="button" key={"contact"+contact.id} onClick={()=>onOpenCrm({tab:"contacts",id:contact.id})} className="flex w-full items-center gap-2 border-t border-[var(--border)] px-3 py-2 text-left hover:bg-[var(--hover)]"><UserRound size={16} className="shrink-0 text-[var(--muted)]"/><span className="min-w-0 flex-1"><strong className="block truncate">{contact.name??contact.email}</strong><span className="block truncate text-[11px] text-[var(--muted)]">{[contact.email,contact.position,contact.organization].filter(Boolean).join(" · ")}</span></span><ChevronRight size={14}/></button>)}</section>}
          {show("documents")&&result.sources.length>0&&<section className="overflow-hidden rounded-lg border border-[var(--border)]"><h3 className="bg-[var(--list)] px-3 py-2 font-medium">Совпадения в документах</h3>{result.sources.map((source,i)=><button type="button" key={sourceKey(source)} disabled={!sourceMail(source)} onClick={()=>openSource(source)} className="flex w-full items-start gap-2 border-t border-[var(--border)] px-3 py-2 text-left hover:bg-[var(--hover)] disabled:opacity-60"><FileText size={16} className="mt-0.5 shrink-0 text-[var(--muted)]"/><span className="min-w-0 flex-1"><strong className="block truncate">{docRef(i)&&`[${docRef(i)}] `}{source.filename}</strong><span className="block text-[11px] text-[var(--muted)]">{searchSourceLabel(source)}</span>{source.excerpt&&<span className="mt-1 line-clamp-2 block break-words">{source.excerpt}</span>}{!sourceMail(source)&&<span className="text-[11px] text-[var(--muted)]">Исходное письмо недоступно в выборке</span>}</span><ChevronRight size={14}/></button>)}</section>}
          {show("mail")&&result.items.length>0&&<section className="overflow-hidden rounded-lg border border-[var(--border)]"><h3 className="bg-[var(--list)] px-3 py-2 font-medium">Письма</h3>{result.items.map((item,i)=><button type="button" key={mailKey(item)} onClick={()=>onOpenEmail(item.login,item.header)} className="flex w-full items-center gap-2 border-t border-[var(--border)] px-3 py-2 text-left hover:bg-[var(--hover)]"><Mail size={16} className="shrink-0 text-[var(--muted)]"/><span className="min-w-0 flex-1"><strong className="block truncate">{mailRef(i)&&`[${mailRef(i)}] `}{item.header.subject||"Без темы"}</strong><span className="block truncate text-[11px] text-[var(--muted)]">{item.header.sender} · {item.header.date}</span></span><ChevronRight size={14}/></button>)}</section>}
          {!loading&&(empty||(tab==="clients"&&!clientCount)||(tab==="mail"&&!result.items.length)||(tab==="documents"&&!result.sources.length))&&<p className="p-3 text-[var(--muted)]">В загруженной выборке нет совпадений{tab!=="all"?" этого типа":""}. Уточните запрос.</p>}
          {result.cursor&&!loading&&<button type="button" onClick={()=>void runSearch(result.query,"local",true)} className="w-full rounded border border-[var(--border)] px-3 py-2 text-[var(--accent)] hover:bg-[var(--hover)]">Загрузить ещё совпадения</button>}
        </>}
      </main>
    </div>}
  </dialog>;
}
