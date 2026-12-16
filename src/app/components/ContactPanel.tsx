"use client";
import { useState, useEffect, useRef } from "react";
import { X, Paperclip, Mail, UserRound, Pin, PinOff } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { useMailPages } from "../useMailPages";
import type { MailAccount, InboxCursor, Page } from "../mailPages";
import type { Email, AttachmentInfo } from "./EmailList";

type ContactDetails={phone:string;mobile:string;organization:string;notes:string;tags:string[]};
const emptyDetails=():ContactDetails=>({phone:"",mobile:"",organization:"",notes:"",tags:[]});
export function ContactDetailsEditor({address}:{address:string}){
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

export default function ContactPanel({pinned,onTogglePin,email,emails,ownAddresses,accounts,convert,onClose,onSelect,onRequestCard}:{pinned?:boolean;onTogglePin?:()=>void;email:Email|null;emails:Email[];ownAddresses:string[];accounts:MailAccount[];convert:(header:unknown,login:string)=>Email;onClose:()=>void;onSelect:(email:Email)=>void;onRequestCard:(address:string)=>void}){
  const [invoiceError,setInvoiceError]=useState("");
  const [tab,setTab]=useState<"history"|"files">("history");
  const own=new Set(ownAddresses.map(a=>a.trim().toLowerCase()));
  const external=(e:Email)=>[...new Set([e.address,...(e.to??[]),...(e.cc??[])].map(a=>a.trim().toLowerCase()).filter(a=>a&&!own.has(a)))];
  const candidates=email?external(email):[];
  const [chosen,setChosen]=useState("");
  const address=candidates.includes(chosen)?chosen:candidates[0];
  const [organizations,setOrganizations]=useState<{inn:string;name:string|null;ogrn:string|null;address:string|null;contacts:string[];invoices:{number:string;date:string;total:number}[]}[]>([]);
  useEffect(()=>{let active=true;setOrganizations([]);if(!address)return;const load=()=>void invoke<{inn:string;name:string|null;ogrn:string|null;address:string|null;contacts:string[];invoices:{number:string;date:string;total:number}[]}[]>("crm_contact",{address}).then(v=>{if(active)setOrganizations(v);}).catch(()=>{});load();const timer=setInterval(load,10000);return()=>{active=false;clearInterval(timer);};},[address]);
  const [expanded,setExpanded]=useState(false);
  type Entry={login:string;header:{folder:string;validity:number;uid:number}};
  const pages=useMailPages<Entry,InboxCursor>(JSON.stringify([expanded,address,accounts]),cursor=>expanded&&address?invoke<Page<Entry,InboxCursor>>("contact_history_page",{accounts,address,cursor,limit:100}):Promise.resolve({items:[],next_cursor:null}),e=>JSON.stringify([e.login,e.header.folder,e.header.validity,e.header.uid]));
  const history=address?pages.items.map(({login,header})=>emails.find(e=>e.account===login&&e.remote?.folder===header.folder&&e.remote.validity===header.validity&&e.remote.uid===header.uid)??convert(header,login)):[];

  const name=email&&address===email.address.trim().toLowerCase()?email.sender:address;
  type FileEntry={login:string;folder:string;validity:number;uid:number;files:AttachmentInfo[]};
  const [indexedFiles,setIndexedFiles]=useState<Record<string,AttachmentInfo[]>>({});
  const fileCache=useRef<Record<string,AttachmentInfo[]>>({});
  const [filesLoading,setFilesLoading]=useState(false);
  const [filesError,setFilesError]=useState("");
  const locationKey=JSON.stringify(pages.items.map(({login,header})=>({login,folder:header.folder,validity:header.validity,uid:header.uid})));
  const accountKey=JSON.stringify(accounts);
  const scope=JSON.stringify([address,accountKey]);
  useEffect(()=>{
    fileCache.current={};
    setIndexedFiles({});
    setFilesLoading(false);
    setFilesError("");
  },[scope]);
  useEffect(()=>{
    if(!expanded||tab!=="files"||!address){setFilesLoading(false);return;}
    let active=true;
    const locations=(JSON.parse(locationKey) as Omit<FileEntry,"files">[]).filter(e=>!Object.prototype.hasOwnProperty.call(fileCache.current,JSON.stringify([e.login,e.folder,e.validity,e.uid])));
    const load=async()=>{
      setFilesError("");
      if(!locations.length){setFilesLoading(false);return;}
      setFilesLoading(true);
      try{

        for(let i=0;i<locations.length;i+=100){
          const entries=await invoke<FileEntry[]>("contact_history_attachments",{accounts:JSON.parse(accountKey),locations:locations.slice(i,i+100)});
          if(!active)return;
          for(const e of entries)fileCache.current[JSON.stringify([e.login,e.folder,e.validity,e.uid])]=e.files;
          setIndexedFiles({...fileCache.current});
        }

      }catch(error){if(active)setFilesError(String(error));}
      finally{if(active)setFilesLoading(false);}
    };
    void load();
    return()=>{active=false;};
  },[expanded,tab,address,locationKey,accountKey]);
  const files=history.flatMap(e=>{
    const indexed=e.remote?indexedFiles[JSON.stringify([e.account,e.remote.folder,e.remote.validity,e.remote.uid])]:undefined;
    return (e.attachments??indexed??[]).map(file=>({email:e,file}));
  });
  return <aside aria-label="Участники переписки" className="flex h-full w-full min-w-0 shrink-0 flex-col overflow-hidden border-l border-[var(--border)] bg-[var(--list)] text-[var(--text)]">
    <header className="flex h-14 shrink-0 items-center justify-between border-b border-[var(--border)] px-4 text-sm font-medium"><span className="mr-auto">Карточка клиента</span><button title={pinned?"Открепить панель":"Закрепить панель"} aria-label={pinned?"Открепить панель":"Закрепить панель"} aria-pressed={!!pinned} onClick={onTogglePin} className="rounded p-2 hover:bg-[var(--hover)]">{pinned?<PinOff size={16}/>:<Pin size={16}/>}</button><button title="Скрыть панель" aria-label="Скрыть панель" onClick={onClose} className="rounded p-2 hover:bg-[var(--hover)]"><X size={16}/></button></header>
    <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
    {!email?<div className="p-5 text-center text-sm text-[var(--muted)]"><UserRound className="mx-auto mb-3" size={28}/>Выберите письмо</div>:<>
      <div className="flex flex-col items-center gap-2 border-b border-[var(--border)] p-4 text-center">
        <div className="flex h-14 w-14 items-center justify-center rounded-full text-lg font-semibold text-white" style={{backgroundColor:email.color}}>{(name??"?").slice(0,2).toUpperCase()}</div>
        <div className="max-w-full break-words font-semibold">{name??"Нет внешнего участника"}</div>
        <div className="max-w-full break-all text-xs text-[var(--muted)]">{address}</div>
        <span className="text-xs text-[var(--muted)]">Внешний участник переписки</span>{candidates.length>1&&<select aria-label="Участник переписки" value={address} onChange={e=>setChosen(e.target.value)} className="w-full rounded bg-[var(--input)] p-2 text-xs">{candidates.map(a=><option key={a}>{a}</option>)}</select>}
      </div>
      {address&&<div className="border-b border-[var(--border)] p-3 text-xs space-y-2"><h3 className="font-semibold">Организация</h3>{organizations.length?organizations.map(o=><div key={o.inn}><div>{o.name??"Организация"}</div><div>ИНН: {o.inn}</div>{o.ogrn&&<div>ОГРН: {o.ogrn}</div>}{o.address&&<div>{o.address}</div>}<h4 className="mt-3 font-semibold">Контакты</h4>{Array.from(new Set(o.contacts)).map(c=><div key={c}>{c}</div>)}<h4 className="mt-3 font-semibold">Выставленные счета</h4>{o.invoices.map((i,n)=><button key={n} className="block w-full text-left border-t border-[var(--border)] py-2 hover:bg-[var(--hover)]" onClick={async()=>{setInvoiceError("");try{const entry=await invoke<Entry|null>("crm_invoice_mail",{inn:o.inn,number:i.number,accounts});if(entry)onSelect(convert(entry.header,entry.login));else setInvoiceError("Исходное письмо не найдено");}catch(e){setInvoiceError(String(e));}}}>{i.number} · {i.date}<div>{(i.total/100).toLocaleString("ru-RU")} ₽</div></button>)}<p role="status">{invoiceError}</p><OrganizationNotes key={o.inn} inn={o.inn}/></div>):<p className="text-[var(--muted)]">Организация пока не определена. <button className="block mt-2 text-[var(--accent)]" onClick={()=>onRequestCard(address)}>Запросить карточку организации</button></p>}</div>}
      {address&&!organizations.length&&<><ManualLink key={`link:${address}`} address={address}/><ContactDetailsEditor key={`details:${address}`} address={address}/></>}
      <details className="shrink-0" onToggle={e=>setExpanded(e.currentTarget.open)}><summary className="cursor-pointer p-3 text-xs font-medium">Вся переписка и вложения</summary>
      <div role="tablist" className="flex shrink-0 border-b border-[var(--border)] text-xs">{(["history","files"] as const).map(t=><button key={t} role="tab" aria-selected={tab===t} onClick={()=>setTab(t)} className={`flex-1 border-b-2 px-2 py-3 ${tab===t?"border-[var(--accent)] text-[var(--accent)]":"border-transparent text-[var(--muted)]"}`}>{t==="history"?"Письма":"Вложения"}</button>)}</div>
      <div className="min-w-0">
        <p className="px-3 py-2 text-xs text-[var(--muted)]">{tab==="history"?"Письма участника из локального архива":"Вложения из локального индекса переписки"}</p>
        {tab==="history"?history.map(e=><button key={JSON.stringify([e.account,e.remote])} onClick={()=>onSelect(e)} className="block w-full border-b border-[var(--border)] px-3 py-3 text-left hover:bg-[var(--hover)]"><span className="flex items-center gap-2 text-xs text-[var(--muted)]"><Mail size={12}/>{e.date}</span><span className="mt-1 block truncate text-sm font-medium">{e.subject}</span><span className="mt-1 line-clamp-2 text-xs text-[var(--muted)]">{e.preview}</span></button>):files.length?files.map(({email:e,file},i)=><button key={i} onClick={()=>onSelect(e)} className="flex w-full items-center gap-2 border-b border-[var(--border)] p-3 text-left hover:bg-[var(--hover)]"><Paperclip size={15} className="shrink-0"/><span className="min-w-0"><span className="block truncate text-xs">{file.filename}</span><span className="block truncate text-xs text-[var(--muted)]">{e.subject}</span></span></button>):<p className="p-3 text-xs text-[var(--muted)]">В загруженной части истории нет сведений о вложениях.</p>}
        {tab==="files"&&filesLoading&&<p role="status" className="p-3 text-xs">Загрузка вложений…</p>}
        {tab==="files"&&filesError&&<p role="alert" className="p-3 text-xs">Ошибка загрузки вложений: {filesError}</p>}
        {pages.error&&<p role="alert" className="p-3 text-xs">Не удалось загрузить историю: {pages.error}</p>}
        {pages.loading&&<p className="p-3 text-xs">Загрузка…</p>}
        {pages.hasMore&&!pages.loading&&<button className="w-full p-3 text-xs" onClick={()=>void pages.loadMore()}>Загрузить ещё</button>}
      </div></details>
    </>}
    </div>
  </aside>;
}

function OrganizationNotes({inn}:{inn:string}){
 const [notes,setNotes]=useState("");
 const [ready,setReady]=useState(false);
 const [status,setStatus]=useState("");
 const key="organization-notes:"+inn;
 useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key}).then(v=>{if(active){setNotes(v??"");setReady(true);}}).catch(e=>{if(active)setStatus(String(e));});return()=>{active=false;};},[key]);
 return <div className="mt-3 space-y-2"><h4 className="font-semibold">Мои заметки</h4><textarea disabled={!ready} rows={4} value={notes} onChange={e=>{setNotes(e.target.value);setStatus("");}} className="w-full rounded border border-[var(--border)] bg-[var(--input)] p-2"/><button disabled={!ready} onClick={async()=>{try{await invoke("save_setting",{key,payload:notes});setStatus("Сохранено");}catch(e){setStatus(String(e));}}}>Сохранить заметки</button><span>{status}</span></div>;
}

function ManualLink({address}:{address:string}){
 const [inn,setInn]=useState("");
 const [status,setStatus]=useState("");
 return <div className="p-3 text-xs space-y-2 border-b border-[var(--border)]"><label className="block">Привязать организацию по ИНН<input className="mt-1 w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" value={inn} onChange={e=>setInn(e.target.value.replace(/\D/g,"").slice(0,12))}/></label><button disabled={![10,12].includes(inn.length)} onClick={async()=>{try{await invoke("crm_link_contact",{address,inn});setStatus("Привязано. Карточка обновится автоматически.");}catch(e){setStatus(String(e));}}}>Привязать</button><p>{status}</p></div>;
}
