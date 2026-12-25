"use client";
import {useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {createLatestRequestGuard} from "../customerProfileRequests";

export type TaskSeed={title:string;note?:string;organizationId?:number|null;managerId?:number|null;sourceMessageId?:string|null;sourceCaseKey?:string|null;priority?:string};
type Task={id:number;title:string;note:string;organizationId:number|null;organizationName:string|null;managerId:number|null;managerName:string|null;sourceMessageId:string|null;sourceCaseKey:string|null;dueAt:number|null;remindAt:number|null;status:string;priority:string;overdue:boolean;reminderDue:boolean};
type Result={rows:Task[];total:number;summary:{open:number;overdue:number;reminders:number};organizations:{id:number;name:string}[];managers:{id:number;name:string}[]};
type Draft={id:number|null;title:string;note:string;organizationId:string;managerId:string;sourceMessageId:string|null;sourceCaseKey:string|null;dueAt:string;remindAt:string;priority:string};
const blank:Draft={id:null,title:"",note:"",organizationId:"",managerId:"",sourceMessageId:null,sourceCaseKey:null,dueAt:"",remindAt:"",priority:"medium"};
const input="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs";
const btn="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)] disabled:opacity-50";
const local=(v:number|null)=>{if(v==null)return "";const d=new Date(v*1000);return new Date(d.getTime()-d.getTimezoneOffset()*60000).toISOString().slice(0,16);};
const unix=(v:string)=>v?Math.floor(new Date(v).getTime()/1000):null;
const date=(v:number|null)=>v==null?"Без срока":new Date(v*1000).toLocaleString("ru-RU");
const priorities:Record<string,string>={high:"Высокий",medium:"Средний",low:"Низкий"};
const statuses:Record<string,string>={open:"В работе",done:"Выполнена",cancelled:"Отменена"};

function TaskEditor({draft,options,busy,update,save,onCancel}:{draft:Draft;options:Pick<Result,"organizations"|"managers">|null;busy:boolean;update:(key:keyof Draft,value:string)=>void;save:()=>void;onCancel:()=>void}){
  return <form className="space-y-3 text-sm" onSubmit={e=>{e.preventDefault();save();}}>
        <h3 id="task-editor-title" className="text-base font-semibold">{draft.id?"Редактирование задачи":"Новая задача"}</h3>
        <input aria-label="Название задачи" required maxLength={300} value={draft.title} onChange={e=>update("title",e.target.value)} autoFocus className={input+" w-full"} placeholder="Что нужно сделать?"/>
        <textarea aria-label="Заметка" maxLength={8000} value={draft.note} onChange={e=>update("note",e.target.value)} rows={2} className={input+" w-full resize-y"} placeholder="Условия и комментарии"/>
        <div className="grid gap-2 sm:grid-cols-2">
          <label>Организация<select className={input+" block w-full"} value={draft.organizationId} onChange={e=>update("organizationId",e.target.value)}><option value="">Не выбрана</option>{options?.organizations.map(o=><option key={o.id} value={o.id}>{o.name}</option>)}</select></label>
          <label>Ответственный<select className={input+" block w-full"} value={draft.managerId} onChange={e=>update("managerId",e.target.value)}><option value="">Не назначен</option>{options?.managers.map(m=><option key={m.id} value={m.id}>{m.name}</option>)}</select></label>
          <label>Срок<input type="datetime-local" className={input+" block w-full"} value={draft.dueAt} onChange={e=>update("dueAt",e.target.value)}/></label>
          <label>Напомнить<input type="datetime-local" className={input+" block w-full"} value={draft.remindAt} onChange={e=>update("remindAt",e.target.value)}/></label>
          <label>Приоритет<select className={input+" block w-full"} value={draft.priority} onChange={e=>update("priority",e.target.value)}>{Object.entries(priorities).map(([v,l])=><option key={v} value={v}>{l}</option>)}</select></label>
        </div>
        {(draft.sourceCaseKey||draft.sourceMessageId)&&<p className="text-[var(--muted)]">Связь с исходным вопросом или письмом сохранится.</p>}
        <div className="flex justify-end gap-2 border-t border-[var(--border)] pt-3"><button type="submit" className={btn+" bg-[var(--accent)] text-[var(--on-accent)]"} disabled={busy||!draft.title.trim()||!options}>Сохранить</button><button type="button" className={btn} disabled={busy} onClick={onCancel}>Отмена</button></div>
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
  return <dialog ref={dialog} aria-labelledby="task-editor-title" className="m-auto max-h-[85vh] w-[min(480px,calc(100vw-32px))] overflow-y-auto rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 text-[var(--text)] shadow-2xl backdrop:bg-black/25" onCancel={e=>{e.preventDefault();if(!pending.current)onClose();}} >
    {!options&&!error&&<p role="status" className="mb-2 text-xs text-[var(--muted)]">Загрузка организаций и менеджеров…</p>}
    {error&&<div role="alert" className="mb-2 text-xs text-[var(--error)]">{error}{!options&&<button type="button" className={btn+" ml-2"} onClick={()=>setRevision(v=>v+1)}>Повторить</button>}</div>}
    <fieldset disabled={busy} className="min-w-0 border-0 p-0">
      <TaskEditor draft={draft} options={options} busy={busy} update={(key,value)=>setDraft(old=>({...old,[key]:value}))} save={()=>void save()} onCancel={onClose}/>
    </fieldset>
  </dialog>;
}

export default function TasksPanel({seed,initialStatus,onOpenMail,onOpenOrganization,onOpenCase}:{seed?:TaskSeed|null;initialStatus?:string;onOpenMail:(login:string,header:unknown)=>void;onOpenOrganization:(id:number)=>void;onOpenCase:(key:string)=>void}){
  const [data,setData]=useState<Result|null>(null);
  const [status,setStatus]=useState(initialStatus??"open");
  const [query,setQuery]=useState("");
  const [search,setSearch]=useState("");
  const [org,setOrg]=useState("");
  const [manager,setManager]=useState("");
  const [offset,setOffset]=useState(0);
  const [revision,setRevision]=useState(0);
  const [draft,setDraft]=useState<Draft|null>(()=>seed?draftFromSeed(seed):null);
  const [loading,setLoading]=useState(true);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  const guard=useRef(createLatestRequestGuard());
  const pending=useRef(false);
  const mounted=useRef(false);
  useEffect(()=>{mounted.current=true;return()=>{mounted.current=false;};},[]);
  useEffect(()=>{
    const request=guard.current.begin();setLoading(true);setError("");setData(null);
    void invoke<Result>("tasks_list",{filter:{status,query:search,organizationId:org?Number(org):null,managerId:manager?Number(manager):null,offset,limit:50}})
    .then(v=>{if(guard.current.isCurrent(request))setData(v);})
    .catch(e=>{if(guard.current.isCurrent(request))setError(String(e));})
    .finally(()=>{if(guard.current.isCurrent(request))setLoading(false);});
    return()=>guard.current.cancel();
  },[status,search,org,manager,offset,revision]);
  const mutate=async(action:()=>Promise<unknown>,close=false)=>{
    if(pending.current)return;pending.current=true;setBusy(true);setError("");
    try{await action();if(mounted.current){if(close)setDraft(null);setRevision(v=>v+1);window.dispatchEvent(new Event("barabachka-tasks-changed"));}}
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
  const openSource=(t:Task)=>void mutate(async()=>{const m=await invoke<{login:string;header:unknown}|null>("tasks_source",{id:t.id});if(!m)throw Error("Исходное письмо больше не доступно.");if(mounted.current)onOpenMail(m.login,m.header);});
  return <section className="flex min-h-0 flex-1 flex-col" aria-label="Задачи и напоминания">
    <div className="shrink-0 space-y-2 border-b border-[var(--border)] p-3">
      <div className="flex flex-wrap items-center gap-2"><h2 className="mr-auto text-sm font-medium">Задачи и напоминания</h2><button className={btn} disabled={busy} onClick={()=>setDraft({...blank})}>+ Задача</button><button className={btn} disabled={loading||busy} onClick={()=>setRevision(v=>v+1)}>Обновить</button></div>
      <div className="flex flex-wrap gap-2 text-xs">{[["open","В работе",data?.summary.open],["overdue","Просрочено",data?.summary.overdue],["reminders","Напоминания",data?.summary.reminders],["done","Выполнено",null],["cancelled","Отменено",null],["all","Все",null]].map(([key,label,count])=><button key={String(key)} className={btn+(status===key?" bg-[var(--selected)]":"")} aria-pressed={status===key} onClick={()=>{setStatus(String(key));setOffset(0);}}>{label}{count!=null?" · "+count:""}</button>)}</div>
      <form className="flex flex-wrap gap-2" onSubmit={e=>{e.preventDefault();setSearch(query);setOffset(0);}}>
        <input aria-label="Поиск задач" placeholder="Поиск задач" value={query} onChange={e=>setQuery(e.target.value)} className={input+" min-w-32 flex-1"}/><button className={btn}>Найти</button>
        <select aria-label="Организация" className={input} value={org} onChange={e=>{setOrg(e.target.value);setOffset(0);}}><option value="">Все организации</option>{data?.organizations.map(o=><option key={o.id} value={o.id}>{o.name}</option>)}</select>
        <select aria-label="Менеджер" className={input} value={manager} onChange={e=>{setManager(e.target.value);setOffset(0);}}><option value="">Все менеджеры</option>{data?.managers.map(m=><option key={m.id} value={m.id}>{m.name}</option>)}</select>
      </form>
    </div>
    <div className="min-h-0 flex-1 space-y-2 overflow-y-auto p-3">
      {error&&<p role="alert" className="text-xs text-[var(--error)]">{error}</p>}
      {draft&&<div className="max-w-xl rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4"><TaskEditor draft={draft} options={data} busy={busy} update={update} save={save} onCancel={()=>setDraft(null)}/></div>}
      {loading&&<p role="status" className="text-xs text-[var(--muted)]">Загрузка задач…</p>}
      {data?.rows.map(t=><article key={t.id} className="space-y-1 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 text-xs">
        <div className="flex flex-wrap items-center gap-2"><strong className="mr-auto break-words">{t.title}</strong><span className={t.overdue?"text-[var(--error)]":"text-[var(--muted)]"}>{t.overdue?"Просрочена":statuses[t.status]}</span><span>{priorities[t.priority]}</span></div>
        <p className="text-[var(--muted)]">{date(t.dueAt)} · {t.organizationName??"Без организации"} · {t.managerName??"Не назначен"}</p>
        {t.note&&<p className="whitespace-pre-wrap break-words">{t.note}</p>}
        {t.remindAt!=null&&<p className={t.reminderDue?"text-[var(--warning)]":"text-[var(--muted)]"}>Напоминание: {date(t.remindAt)}</p>}
        <div className="flex flex-wrap gap-1">{t.status==="open"?<><button className={btn} disabled={busy} onClick={()=>action(t.id,"done")}>Выполнено</button><button className={btn} disabled={busy} onClick={()=>action(t.id,"cancelled")}>Отменить</button></>:<button className={btn} disabled={busy} onClick={()=>action(t.id,"reopen")}>Возобновить</button>}
          {t.reminderDue&&<button className={btn} disabled={busy} onClick={()=>action(t.id,"ack")}>Прочитал напоминание</button>}
          <button className={btn} disabled={busy} onClick={()=>edit(t)}>Изменить</button>
          {t.sourceMessageId&&<button className={btn} disabled={busy} onClick={()=>openSource(t)}>Письмо</button>}
          {t.organizationId!=null&&<button className={btn} onClick={()=>onOpenOrganization(t.organizationId!)}>Клиент</button>}
          {t.sourceCaseKey&&<button className={btn} onClick={()=>onOpenCase(t.sourceCaseKey!)}>Вопрос</button>}
        </div>
      </article>)}
      {data&&!data.rows.length&&<p className="text-xs text-[var(--muted)]">Нет задач в этой выборке.</p>}
      {data&&<div className="flex justify-between"><button className={btn} disabled={!offset} onClick={()=>setOffset(v=>Math.max(0,v-50))}>Назад</button><span className="text-xs">{data.total?offset+1:0}–{Math.min(data.total,offset+50)} / {data.total}</span><button className={btn} disabled={offset+50>=data.total} onClick={()=>setOffset(v=>v+50)}>Далее</button></div>}
    </div>
  </section>;
}
