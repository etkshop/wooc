"use client";
import {useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {Check,ChevronRight,Clock,Mail,Plus,RefreshCw,Pencil} from "lucide-react";
import {createLatestRequestGuard} from "../customerProfileRequests";

export type TaskSeed={title:string;note?:string;organizationId?:number|null;managerId?:number|null;sourceMessageId?:string|null;sourceCaseKey?:string|null;priority?:string};
type Task={id:number;title:string;note:string;organizationId:number|null;organizationName:string|null;managerId:number|null;managerName:string|null;sourceMessageId:string|null;sourceCaseKey:string|null;dueAt:number|null;remindAt:number|null;status:string;priority:string;overdue:boolean;reminderDue:boolean};
type Result={rows:Task[];total:number;summary:{open:number;overdue:number;reminders:number};organizations:{id:number;name:string}[];managers:{id:number;name:string}[]};
type Draft={id:number|null;title:string;note:string;organizationId:string;managerId:string;sourceMessageId:string|null;sourceCaseKey:string|null;dueAt:string;remindAt:string;priority:string};
const blank:Draft={id:null,title:"",note:"",organizationId:"",managerId:"",sourceMessageId:null,sourceCaseKey:null,dueAt:"",remindAt:"",priority:"medium"};
const input="ui-field";
const btn="ui-button";
const local=(v:number|null)=>{if(v==null)return "";const d=new Date(v*1000);return new Date(d.getTime()-d.getTimezoneOffset()*60000).toISOString().slice(0,16);};
const unix=(v:string)=>v?Math.floor(new Date(v).getTime()/1000):null;
const date=(v:number|null)=>v==null?"Без срока":new Date(v*1000).toLocaleString("ru-RU");
const priorities:Record<string,string>={high:"Высокий",medium:"Средний",low:"Низкий"};
const statuses:Record<string,string>={open:"В работе",done:"Выполнена",cancelled:"Отменена"};

function TaskEditor({draft,options,busy,update,save,onCancel}:{draft:Draft;options:Pick<Result,"organizations"|"managers">|null;busy:boolean;update:(key:keyof Draft,value:string)=>void;save:()=>void;onCancel:()=>void}){
  return <form className="space-y-3 text-xs" onSubmit={e=>{e.preventDefault();save();}}>
        <h3 id="task-editor-title" className="text-base font-semibold">{draft.id?"Редактирование задачи":"Новая задача"}</h3>
        <input aria-label="Название задачи" required maxLength={300} value={draft.title} onChange={e=>update("title",e.target.value)} autoFocus className={input+" w-full"} placeholder="Что нужно сделать?"/>
        <textarea aria-label="Заметка" maxLength={8000} value={draft.note} onChange={e=>update("note",e.target.value)} rows={2} className={input+" w-full resize-y"} placeholder="Условия и комментарии"/>
        <div className="grid gap-2 grid-cols-2">
          <label>Организация<select className={input+" block w-full"} value={draft.organizationId} onChange={e=>update("organizationId",e.target.value)}><option value="">Не выбрана</option>{options?.organizations.map(o=><option key={o.id} value={o.id}>{o.name}</option>)}</select></label>
          <label>Ответственный<select className={input+" block w-full"} value={draft.managerId} onChange={e=>update("managerId",e.target.value)}><option value="">Не назначен</option>{options?.managers.map(m=><option key={m.id} value={m.id}>{m.name}</option>)}</select></label>
          <label>Срок<input type="datetime-local" className={input+" block w-full"} value={draft.dueAt} onChange={e=>update("dueAt",e.target.value)}/></label>
          <label>Напомнить<input type="datetime-local" className={input+" block w-full"} value={draft.remindAt} onChange={e=>update("remindAt",e.target.value)}/></label>
        </div>
        <details open={draft.priority!=="medium"} className="border-t border-[var(--border)] pt-2"><summary className="cursor-pointer text-[var(--muted)]">Дополнительно · приоритет: {priorities[draft.priority]}</summary><label className="mt-2 block">Приоритет<select className={input+" block w-full"} value={draft.priority} onChange={e=>update("priority",e.target.value)}>{Object.entries(priorities).map(([v,l])=><option key={v} value={v}>{l}</option>)}</select></label>
        </details>
        {(draft.sourceCaseKey||draft.sourceMessageId)&&<p className="text-[var(--muted)]">Связь с исходным вопросом или письмом сохранится.</p>}
        <div className="flex justify-end gap-2 border-t border-[var(--border)] pt-3"><button type="submit" className="ui-primary" disabled={busy||!draft.title.trim()||!options}>Сохранить</button><button type="button" className={btn} disabled={busy} onClick={onCancel}>Отмена</button></div>
      </form>;
}

function draftFromSeed(seed:TaskSeed):Draft{
  return {...blank,...seed,organizationId:seed.organizationId?String(seed.organizationId):"",managerId:seed.managerId?String(seed.managerId):"",sourceMessageId:seed.sourceMessageId??null,sourceCaseKey:seed.sourceCaseKey??null,priority:seed.priority??"medium"};
}
function taskPayload(draft:Draft){
  const dueAt=unix(draft.dueAt),remindAt=unix(draft.remindAt);
  if((dueAt!==null&&!Number.isFinite(dueAt))||(remindAt!==null&&!Number.isFinite(remindAt)))throw Error("Проверьте сроки.");
  return {...draft,organizationId:draft.organizationId?Number(draft.organizationId):null,managerId:draft.managerId?Number(draft.managerId):null,dueAt,remindAt};
}

export function TaskModal({seed,onClose,onSaved}:{seed:TaskSeed;onClose:()=>void;onSaved:()=>void}){
  const [draft,setDraft]=useState(()=>draftFromSeed(seed));
  const [options,setOptions]=useState<Pick<Result,"organizations"|"managers">|null>(null);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const [revision,setRevision]=useState(0);
  const pending=useRef(false);
  const dialog=useRef<HTMLDialogElement>(null);
  useEffect(()=>{
    const el=dialog.current;if(el&&!el.open)el.showModal();
    return()=>{if(el?.open)el.close();};
  },[]);
  useEffect(()=>{
    let active=true;setError("");
    void invoke<Result>("tasks_list",{filter:{status:"open",limit:1}}).then(v=>{if(active)setOptions(v);}).catch(e=>{if(active)setError(String(e));});
    return()=>{active=false;};
  },[revision]);
  const save=async()=>{
    if(pending.current||!options||!draft.title.trim())return;
    pending.current=true;setBusy(true);setError("");
    try{await invoke("tasks_save",{task:taskPayload(draft)});}
    catch(e){setError(String(e));setBusy(false);pending.current=false;return;}
    pending.current=false;
    window.dispatchEvent(new Event("barabachka-tasks-changed"));onSaved();
  };
  return <dialog ref={dialog} aria-labelledby="task-editor-title" className="m-auto max-h-[85vh] w-[min(480px,calc(100vw-32px))] overflow-y-auto ui-dialog p-4" onCancel={e=>{e.preventDefault();if(!pending.current)onClose();}} >
    {!options&&!error&&<p role="status" className="mb-2 text-xs text-[var(--muted)]">Загрузка организаций и менеджеров…</p>}
    {error&&<div role="alert" className="mb-2 text-xs text-[var(--error)]">{error}{!options&&<button type="button" className={btn+" ml-2"} onClick={()=>setRevision(v=>v+1)}>Повторить</button>}</div>}
    <fieldset disabled={busy} className="min-w-0 border-0 p-0">
      <TaskEditor draft={draft} options={options} busy={busy} update={(key,value)=>setDraft(old=>({...old,[key]:value}))} save={()=>void save()} onCancel={onClose}/>
    </fieldset>
  </dialog>;
}

export type TaskNavigationState={status:string;query:string;search:string;org:string;manager:string;offset:number;selectedId:number|null;filtersOpen:boolean};
export default function TasksPanel({seed,initialStatus,onOpenMail,onOpenOrganization,onOpenCase,navigationState,onNavigationState}:{navigationState?:TaskNavigationState;onNavigationState?:(state:TaskNavigationState)=>void;seed?:TaskSeed|null;initialStatus?:string;onOpenMail:(login:string,header:unknown)=>void;onOpenOrganization:(id:number)=>void;onOpenCase:(key:string)=>void}){
  const [data,setData]=useState<Result|null>(null);
  const [status,setStatus]=useState(navigationState?.status??initialStatus??"open");
  const [query,setQuery]=useState(navigationState?.query??"");
  const [search,setSearch]=useState(navigationState?.search??"");
  const [org,setOrg]=useState(navigationState?.org??"");
  const [manager,setManager]=useState(navigationState?.manager??"");
  const [offset,setOffset]=useState(navigationState?.offset??0);
  const [selectedId,setSelectedId]=useState<number|null>(navigationState?.selectedId??null);
  const [filtersOpen,setFiltersOpen]=useState(navigationState?.filtersOpen??false);
  const navCallback=useRef(onNavigationState);navCallback.current=onNavigationState;
  useEffect(()=>{navCallback.current?.({status,query,search,org,manager,offset,selectedId,filtersOpen});},[status,query,search,org,manager,offset,selectedId,filtersOpen]);
  const [options,setOptions]=useState<Pick<Result,"organizations"|"managers">|null>(null);
  const editorDialog=useRef<HTMLDialogElement>(null);
  const [revision,setRevision]=useState(0);
  const [draft,setDraft]=useState<Draft|null>(()=>seed?draftFromSeed(seed):null);
  const [loading,setLoading]=useState(true);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const guard=useRef(createLatestRequestGuard());
  const pending=useRef(false);
  const mounted=useRef(false);
  useEffect(()=>{mounted.current=true;return()=>{mounted.current=false;};},[]);
  useEffect(()=>{const refresh=()=>setRevision(v=>v+1);window.addEventListener("barabachka-tasks-changed",refresh);return()=>window.removeEventListener("barabachka-tasks-changed",refresh);},[]);
  useEffect(()=>{const el=editorDialog.current;if(draft&&el&&!el.open)el.showModal();else if(!draft&&el?.open)el.close();},[!!draft]);
  useEffect(()=>{
    const request=guard.current.begin();setLoading(true);setError("");setData(null);
    void invoke<Result>("tasks_list",{filter:{status,query:search,organizationId:org?Number(org):null,managerId:manager?Number(manager):null,offset,limit:50}})
    .then(v=>{if(guard.current.isCurrent(request)){setOptions({organizations:v.organizations,managers:v.managers});if(offset>0&&offset>=v.total){setOffset(Math.max(0,Math.floor((v.total-1)/50)*50));return;}setData(v);setSelectedId(old=>v.rows.some(t=>t.id===old)?old:v.rows[0]?.id??null);}})
    .catch(e=>{if(guard.current.isCurrent(request))setError(String(e));})
    .finally(()=>{if(guard.current.isCurrent(request))setLoading(false);});
    return()=>guard.current.cancel();
  },[status,search,org,manager,offset,revision]);
  const mutate=async(action:()=>Promise<unknown>,close=false)=>{
    if(pending.current)return;pending.current=true;setBusy(true);setError("");
    try{await action();if(mounted.current){if(close)setDraft(null);window.dispatchEvent(new Event("barabachka-tasks-changed"));}}
    catch(e){if(mounted.current)setError(String(e));}
    finally{pending.current=false;if(mounted.current)setBusy(false);}
  };
  const save=()=>{
    if(!draft)return;
    try{const task=taskPayload(draft);void mutate(()=>invoke("tasks_save",{task}),true);}catch(e){setError(String(e));}
  };
  const edit=(t:Task)=>setDraft({id:t.id,title:t.title,note:t.note,organizationId:t.organizationId==null?"":String(t.organizationId),managerId:t.managerId==null?"":String(t.managerId),sourceMessageId:t.sourceMessageId,sourceCaseKey:t.sourceCaseKey,dueAt:local(t.dueAt),remindAt:local(t.remindAt),priority:t.priority});
  const update=(key:keyof Draft,value:string)=>setDraft(old=>old?{...old,[key]:value}:old);
  const action=(id:number,action:string)=>void mutate(()=>invoke("tasks_action",{id,action}));
  const openSource=async(t:Task)=>{if(pending.current)return;pending.current=true;setBusy(true);setError("");try{const m=await invoke<{login:string;header:unknown}|null>("tasks_source",{id:t.id});if(!m)throw Error("Исходное письмо больше не доступно.");if(mounted.current)onOpenMail(m.login,m.header);}catch(e){if(mounted.current)setError(String(e));}finally{pending.current=false;if(mounted.current)setBusy(false);}};
  const selected=data?.rows.find(t=>t.id===selectedId)??null;
  return <section className="flex min-h-0 min-w-0 flex-1 flex-col" aria-label="Задачи и напоминания">
    <header className="shrink-0 border-b border-[var(--border)] px-3 py-2"><div className="mx-auto max-w-6xl space-y-2">
      <div className="flex flex-wrap items-center gap-2"><div className="mr-auto"><h2 className="text-sm font-semibold">Задачи и напоминания</h2></div><button type="button" className="ui-primary" disabled={busy} onClick={()=>setDraft({...blank})}><Plus size={14}/> Задача</button><button type="button" title="Обновить" aria-label="Обновить задачи" className={btn} disabled={loading||busy} onClick={()=>setRevision(v=>v+1)}><RefreshCw size={14}/></button></div>
      <div className="flex flex-wrap items-center gap-1 text-xs">{[["open","В работе",data?.summary.open],["overdue","Просрочено",data?.summary.overdue],["reminders","Напоминания",data?.summary.reminders],["done","Выполнено",null]].map(([key,label,count])=><button type="button" key={String(key)} className={btn+(status===key?" bg-[var(--selected)] font-medium":"")} aria-pressed={status===key} onClick={()=>{setStatus(String(key));setOffset(0);}}>{label}{count!=null?" · "+count:""}</button>)}<select aria-label="Другие статусы" className={input} value={["all","cancelled"].includes(status)?status:""} onChange={e=>{if(e.target.value){setStatus(e.target.value);setOffset(0);}}}><option value="">Другие</option><option value="all">Все задачи</option><option value="cancelled">Отменённые</option></select></div>
      <form className="flex flex-wrap items-center gap-1.5" onSubmit={e=>{e.preventDefault();setSearch(query);setOffset(0);}}>
        <input aria-label="Поиск задач" placeholder="Название, заметка или клиент" value={query} onChange={e=>setQuery(e.target.value)} className={input+" min-w-32 flex-1"}/><button type="submit" className={btn}>Найти</button><button type="button" className={btn} aria-expanded={filtersOpen} onClick={()=>setFiltersOpen(v=>!v)}>Фильтры{org||manager?" •":""}</button>
        {filtersOpen&&<div className="flex w-full flex-wrap gap-1.5"><select aria-label="Организация" className={input+" min-w-0 max-w-full"} value={org} onChange={e=>{setOrg(e.target.value);setOffset(0);}}><option value="">Все организации</option>{options?.organizations.map(o=><option key={o.id} value={o.id}>{o.name}</option>)}</select><select aria-label="Менеджер" className={input} value={manager} onChange={e=>{setManager(e.target.value);setOffset(0);}}><option value="">Все менеджеры</option>{options?.managers.map(m=><option key={m.id} value={m.id}>{m.name}</option>)}</select><button type="button" className={btn} onClick={()=>{setOrg("");setManager("");setOffset(0);}}>Сбросить</button></div>}
      </form>
    </div></header>
    <div className="min-h-0 flex-1 overflow-y-auto p-3"><div className="mx-auto max-w-6xl space-y-2">
      {error&&<div role="alert" className="rounded border border-[var(--border)] p-2 text-xs text-[var(--error)]">{error}<button type="button" className={btn+" ml-2"} onClick={()=>setRevision(v=>v+1)}>Повторить</button></div>}
      {loading&&<p role="status" className="text-xs text-[var(--muted)]">Загрузка задач…</p>}
      {data&&data.rows.length>0&&<div className="grid items-start gap-3 lg:grid-cols-[minmax(0,1.1fr)_minmax(0,0.9fr)]">
        <div className="min-w-0 divide-y divide-[var(--border)] overflow-hidden rounded-lg border border-[var(--border)]">
          {data.rows.map(t=><div key={t.id} className={`flex min-w-0 items-center gap-2 px-2 py-2 ${selected?.id===t.id?"bg-[var(--selected)]":"hover:bg-[var(--hover)]"}`}>
            {t.status==="open"?<button type="button" title="Выполнить задачу" aria-label={"Выполнить: "+t.title} disabled={busy} onClick={()=>action(t.id,"done")} className="flex h-5 w-5 shrink-0 items-center justify-center rounded-full border border-[var(--muted)] text-transparent hover:text-[var(--success)] disabled:opacity-50"><Check size={12}/></button>:<span className="shrink-0 text-[var(--muted)]"><Check size={16}/></span>}
            <button type="button" aria-pressed={selected?.id===t.id} onClick={()=>setSelectedId(t.id)} className="flex min-w-0 flex-1 items-center gap-2 text-left text-xs"><span className="min-w-0 flex-1"><strong className="block truncate" title={t.title}>{t.title}</strong><span className="mt-0.5 block truncate text-[11px] text-[var(--muted)]">{t.organizationName??"Без организации"}{t.managerName?" · "+t.managerName:""}</span><span className={`mt-0.5 block text-[11px] ${t.overdue?"text-[var(--error)]":"text-[var(--muted)]"}`}>{t.overdue?"Просрочено · ":""}{date(t.dueAt)}{t.reminderDue?" · Напоминание":""}{t.priority==="high"?" · Высокий приоритет":""}</span></span><ChevronRight size={14} className="shrink-0 text-[var(--muted)]"/></button>
          </div>)}
        </div>
        {selected&&<article key={selected.id} className="min-w-0 space-y-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 text-xs lg:sticky lg:top-0">
          <div className="flex items-start gap-2"><div className="min-w-0 flex-1"><p className={selected.overdue?"text-[var(--error)]":"text-[var(--muted)]"}>{selected.overdue?"Просрочена":statuses[selected.status]??selected.status}</p><h3 className="mt-1 break-words text-sm font-semibold">{selected.title}</h3></div><button type="button" className={btn} disabled={busy} title="Изменить задачу" aria-label="Изменить задачу" onClick={()=>edit(selected)}><Pencil size={14}/></button></div>
          <div className="space-y-1 border-t border-[var(--border)] pt-2"><p><span className="text-[var(--muted)]">Срок: </span>{date(selected.dueAt)}</p><p><span className="text-[var(--muted)]">Клиент: </span>{selected.organizationName??"Не выбран"}</p><p><span className="text-[var(--muted)]">Ответственный: </span>{selected.managerName??"Не назначен"}</p><p><span className="text-[var(--muted)]">Приоритет: </span>{priorities[selected.priority]??selected.priority}</p>{selected.remindAt!=null&&<p className={selected.reminderDue?"text-[var(--warning)]":"text-[var(--muted)]"}><Clock size={12} className="mr-1 inline"/>Напоминание: {date(selected.remindAt)}</p>}</div>
          {selected.note&&<div className="border-t border-[var(--border)] pt-2"><p className="mb-1 font-medium">Комментарий</p><p className="whitespace-pre-wrap break-words leading-relaxed">{selected.note}</p></div>}
          <div className="flex flex-wrap gap-1.5">{selected.sourceMessageId&&<button type="button" className={btn+" inline-flex items-center gap-1"} disabled={busy} onClick={()=>void openSource(selected)}><Mail size={13}/> Письмо</button>}{selected.organizationId!=null&&<button type="button" className={btn} onClick={()=>onOpenOrganization(selected.organizationId!)}>Клиент</button>}{selected.sourceCaseKey&&<button type="button" className={btn} onClick={()=>onOpenCase(selected.sourceCaseKey!)}>Вопрос</button>}</div>
          <div className="flex flex-wrap gap-1.5 border-t border-[var(--border)] pt-2">{selected.status==="open"?<><button type="button" className="ui-primary" disabled={busy} onClick={()=>action(selected.id,"done")}>Выполнено</button><button type="button" className={btn} disabled={busy} onClick={()=>action(selected.id,"cancelled")}>Отменить задачу</button></>:<button type="button" className={btn} disabled={busy} onClick={()=>action(selected.id,"reopen")}>Возобновить</button>}{selected.reminderDue&&<button type="button" className={btn} disabled={busy} onClick={()=>action(selected.id,"ack")}>Прочитал напоминание</button>}</div>
        </article>}
      </div>}
      {data&&!data.rows.length&&<div className="rounded-lg border border-[var(--border)] p-4 text-xs"><h3 className="font-medium">Нет задач в этой выборке</h3><p className="mt-1 text-[var(--muted)]">Можно изменить фильтры или создать новую задачу.</p></div>}
      {data&&data.total>50&&<div className="flex items-center justify-between"><button type="button" className={btn} disabled={!offset} onClick={()=>setOffset(v=>Math.max(0,v-50))}>Назад</button><span className="text-xs">{data.total?offset+1:0}–{Math.min(data.total,offset+50)} / {data.total}</span><button type="button" className={btn} disabled={offset+50>=data.total} onClick={()=>setOffset(v=>v+50)}>Далее</button></div>}
    </div></div>
    <dialog ref={editorDialog} aria-labelledby="task-editor-title" className="m-auto max-h-[85vh] w-[min(460px,calc(100vw-32px))] overflow-y-auto ui-dialog p-4" onCancel={e=>{e.preventDefault();if(!pending.current)setDraft(null);}}>
      {draft&&<>{error&&<p role="alert" className="mb-2 text-xs text-[var(--error)]">{error}</p>}{!options&&<p className="mb-2 text-xs text-[var(--muted)]">Загрузка клиентов и менеджеров… <button type="button" className={btn} onClick={()=>setRevision(v=>v+1)}>Повторить</button></p>}<fieldset disabled={busy} className="min-w-0 border-0 p-0"><TaskEditor draft={draft} options={options} busy={busy} update={update} save={save} onCancel={()=>setDraft(null)}/></fieldset></>}
    </dialog>
  </section>;
}
