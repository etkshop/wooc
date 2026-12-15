"use client";
import { useState, useEffect } from "react";
import { X, Paperclip, Mail, UserRound } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import type { Email } from "./EmailList";

type ContactDetails={phone:string;mobile:string;organization:string;notes:string;tags:string[]};
const emptyDetails=():ContactDetails=>({phone:"",mobile:"",organization:"",notes:"",tags:[]});
function ContactDetailsEditor({address}:{address:string}){
  const [details,setDetails]=useState<ContactDetails>(emptyDetails);
  const [ready,setReady]=useState(false);
  const [saving,setSaving]=useState(false);
  const [status,setStatus]=useState("");
  const [tag,setTag]=useState("");
  const key="contact-details:"+address;
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key}).then(raw=>{if(active){if(raw)setDetails({...emptyDetails(),...JSON.parse(raw)});setReady(true);}}).catch(()=>{if(active)setStatus("Не удалось загрузить карточку");});return()=>{active=false;};},[key]);
  const save=async()=>{setSaving(true);setStatus("");try{await invoke("save_setting",{key,payload:JSON.stringify(details)});setStatus("Сохранено");}catch{setStatus("Ошибка сохранения");}finally{setSaving(false);}};
  const fieldClass="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-xs";
  return <div className="space-y-3 border-b border-[var(--border)] p-3 text-xs">
    <fieldset disabled={!ready||saving} className="space-y-3">
      <legend className="mb-2 font-semibold">Особые пометки клиента</legend>
      <div className="flex flex-wrap gap-1">{details.tags.map(t=><span key={t} className="flex items-center gap-1 rounded bg-[var(--selected)] px-2 py-1">{t}<button aria-label={"Удалить "+t} onClick={()=>setDetails(d=>({...d,tags:d.tags.filter(x=>x!==t)}))}><X size={12}/></button></span>)}</div>
      <div className="flex flex-wrap gap-1">{["Постоянщик","Трудный клиент","VIP","Новый клиент"].filter(t=>!details.tags.includes(t)).map(t=><button key={t} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>setDetails(d=>({...d,tags:[...d.tags,t]}))}>+ {t}</button>)}</div>
      <div className="flex gap-1"><input aria-label="Своя метка" placeholder="Своя метка" className={fieldClass} value={tag} onChange={e=>setTag(e.target.value)}/><button disabled={!tag.trim()} className="rounded border border-[var(--border)] px-2" onClick={()=>{setDetails(d=>({...d,tags:[...new Set([...d.tags,tag.trim()])]}));setTag("");}}>+</button></div>
      <div className="space-y-2"><h3 className="font-semibold">Контакты</h3>{(["organization","phone","mobile"] as const).map((f,i)=><label key={f} className="block space-y-1"><span className="text-[var(--muted)]">{["Организация","Рабочий телефон","Мобильный телефон"][i]}</span><input className={fieldClass} value={details[f]} onChange={e=>setDetails(d=>({...d,[f]:e.target.value}))}/></label>)}</div>
      <label className="block space-y-1"><span className="font-semibold">Заметки о клиенте</span><textarea rows={4} className={fieldClass} value={details.notes} onChange={e=>setDetails(d=>({...d,notes:e.target.value}))}/></label>
      <button onClick={save} className="w-full rounded bg-[var(--accent)] px-2 py-2 text-white">{saving?"Сохранение…":"Сохранить карточку"}</button>
    </fieldset><p role="status" className="text-[var(--muted)]">{status}</p>
  </div>;
}

export default function ContactPanel({email,emails,ownAddresses,onClose,onSelect}:{email:Email|null;emails:Email[];ownAddresses:string[];onClose:()=>void;onSelect:(email:Email)=>void}){
  const [tab,setTab]=useState<"history"|"files">("history");
  const own=new Set(ownAddresses.map(a=>a.trim().toLowerCase()));
  const external=(e:Email)=>[...new Set([e.address,...(e.to??[]),...(e.cc??[])].map(a=>a.trim().toLowerCase()).filter(a=>a&&!own.has(a)))];
  const candidates=email?external(email):[];
  const [chosen,setChosen]=useState("");
  const address=candidates.includes(chosen)?chosen:candidates[0];
  const history=address?emails.filter(e=>!e.localDraft&&external(e).includes(address)).sort((a,b)=>(b.timestamp??0)-(a.timestamp??0)):[];
  const name=email&&address===email.address.trim().toLowerCase()?email.sender:address;
  const files=history.flatMap(e=>(e.attachments??[]).map(file=>({email:e,file})));
  return <aside aria-label="Участники переписки" className="flex h-full w-full min-w-0 shrink-0 flex-col overflow-y-auto border-l border-[var(--border)] bg-[var(--list)] text-[var(--text)]">
    <header className="flex h-14 shrink-0 items-center justify-between border-b border-[var(--border)] px-4 text-sm font-medium">Контакт<button title="Скрыть панель" aria-label="Скрыть панель" onClick={onClose} className="rounded p-2 hover:bg-[var(--hover)]"><X size={16}/></button></header>
    {!email?<div className="p-5 text-center text-sm text-[var(--muted)]"><UserRound className="mx-auto mb-3" size={28}/>Выберите письмо</div>:<>
      <div className="flex flex-col items-center gap-2 border-b border-[var(--border)] p-5 text-center">
        <div className="flex h-14 w-14 items-center justify-center rounded-full text-lg font-semibold text-white" style={{backgroundColor:email.color}}>{(name??"?").slice(0,2).toUpperCase()}</div>
        <div className="max-w-full break-words font-semibold">{name??"Нет внешнего участника"}</div>
        <div className="max-w-full break-all text-xs text-[var(--muted)]">{address}</div>
        <span className="text-xs text-[var(--muted)]">Внешний участник переписки</span>{candidates.length>1&&<select aria-label="Участник переписки" value={address} onChange={e=>setChosen(e.target.value)} className="w-full rounded bg-[var(--input)] p-2 text-xs">{candidates.map(a=><option key={a}>{a}</option>)}</select>}
      </div>
      {address&&<p className="border-b border-[var(--border)] p-3 text-xs text-[var(--muted)]">Метки и заметки будут доступны после привязки к организации по ИНН.</p>}
      <details className="shrink-0"><summary className="cursor-pointer p-3 text-xs font-medium">История и вложения</summary>
      <div role="tablist" className="flex shrink-0 border-b border-[var(--border)] text-xs">{(["history","files"] as const).map(t=><button key={t} role="tab" aria-selected={tab===t} onClick={()=>setTab(t)} className={`flex-1 border-b-2 px-2 py-3 ${tab===t?"border-[var(--accent)] text-[var(--accent)]":"border-transparent text-[var(--muted)]"}`}>{t==="history"?"Письма":"Вложения"}</button>)}</div>
      <div className="max-h-[320px] overflow-y-auto">
        <p className="px-3 py-2 text-xs text-[var(--muted)]">{tab==="history"?"Загруженные письма участника":"Известные вложения загруженных писем"}</p>
        {tab==="history"?history.map(e=><button key={e.id} onClick={()=>onSelect(e)} className="block w-full border-b border-[var(--border)] px-3 py-3 text-left hover:bg-[var(--hover)]"><span className="flex items-center gap-2 text-xs text-[var(--muted)]"><Mail size={12}/>{e.date}</span><span className="mt-1 block truncate text-sm font-medium">{e.subject}</span><span className="mt-1 line-clamp-2 text-xs text-[var(--muted)]">{e.preview}</span></button>):files.length?files.map(({email:e,file},i)=><button key={i} onClick={()=>onSelect(e)} className="flex w-full items-center gap-2 border-b border-[var(--border)] p-3 text-left hover:bg-[var(--hover)]"><Paperclip size={15} className="shrink-0"/><span className="min-w-0"><span className="block truncate text-xs">{file.filename}</span><span className="block truncate text-xs text-[var(--muted)]">{e.subject}</span></span></button>):<p className="p-3 text-xs text-[var(--muted)]">Нет загруженных сведений о вложениях.</p>}
      </div></details>
    </>}
  </aside>;
}
