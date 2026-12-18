"use client";
import { memo, useState, useEffect, useRef } from "react";
import { X, Paperclip, Mail, UserRound, Pin, PinOff, Copy, Check } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { useMailPages } from "../useMailPages";
import type { MailAccount, InboxCursor, Page } from "../mailPages";
import type { Email, AttachmentInfo } from "./EmailList";
import { useDialogs } from "./Dialogs";

type ContactDetails={phone:string;mobile:string;organization:string;notes:string;tags:string[]};
const emptyDetails=():ContactDetails=>({phone:"",mobile:"",organization:"",notes:"",tags:[]});

function useCopy(){
  const dialogs=useDialogs();
  const [copied,setCopied]=useState("");
  const copy=async(text:string,label?:string)=>{
    if(!text.trim())return;
    try{
      if(navigator.clipboard?.writeText)await navigator.clipboard.writeText(text);
      else{
        const area=document.createElement("textarea");area.value=text;area.style.position="fixed";area.style.opacity="0";document.body.appendChild(area);area.select();document.execCommand("copy");area.remove();
      }
      setCopied(label??text);
      dialogs.notify("Скопировано: "+(label??text),"success",{duration:1600});
      window.setTimeout(()=>setCopied(old=>old===label?"":old),1400);
    }catch(e){dialogs.notify("Не удалось скопировать: "+String(e),"error");}
  };
  return {copy,copied};
}

function CopyButton({value,label,disabled}:{value:string;label?:string;disabled?:boolean}){
  const {copy,copied}=useCopy();
  const active=copied===label;
  return <button type="button" title={label?"Копировать "+label:"Копировать"} aria-label={label?"Копировать "+label:"Копировать"} disabled={disabled||!value.trim()} onClick={()=>void copy(value,label)} className="shrink-0 rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:opacity-30">
    {active?<Check size={12} className="text-[var(--success)]"/>:<Copy size={12}/>}
  </button>;
}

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
  return <div className="space-y-3 p-3 text-xs">
    <fieldset disabled={!ready||saving} className="space-y-3">
      <legend className="sr-only">Особые пометки клиента</legend>
      <div>
        <div className="mb-1 text-[11px] font-medium text-[var(--text-secondary)]">Особые пометки клиента</div>
        <div className="flex flex-wrap gap-1">{details.tags.map(t=><span key={t} className="flex items-center gap-1 rounded bg-[var(--selected)] px-2 py-1">{t}<button type="button" aria-label={"Удалить "+t} onClick={()=>setDetails(d=>({...d,tags:d.tags.filter(x=>x!==t)}))}><X size={12}/></button></span>)}</div>
        <div className="mt-1.5 flex flex-wrap gap-1">{["Постоянщик","Трудный клиент","VIP","Новый клиент"].filter(t=>!details.tags.includes(t)).map(t=><button type="button" key={t} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>setDetails(d=>({...d,tags:[...d.tags,t]}))}>+ {t}</button>)}</div>
        <div className="mt-1.5 flex gap-1"><input aria-label="Своя метка" placeholder="Своя метка" className={fieldClass} value={tag} onChange={e=>setTag(e.target.value)}/><button type="button" disabled={!tag.trim()} className="rounded border border-[var(--border)] px-2 disabled:opacity-40" onClick={()=>{setDetails(d=>({...d,tags:[...new Set([...d.tags,tag.trim()])]}));setTag("");}}>+</button></div>
      </div>
      <div className="space-y-2">
        <h3 className="text-[11px] font-medium text-[var(--text-secondary)]">Контакты</h3>
        {(["organization","phone","mobile"] as const).map((f,i)=><label key={f} className="block space-y-1"><span className="text-[var(--muted)]">{["Организация","Рабочий телефон","Мобильный телефон"][i]}</span><span className="flex items-center gap-1"><input className={fieldClass} value={details[f]} onChange={e=>setDetails(d=>({...d,[f]:e.target.value}))}/>{f!=="organization"&&<CopyButton value={details[f]} label={["","Рабочий телефон","Мобильный телефон"][i]}/>}</span></label>)}
      </div>
      <label className="block space-y-1"><span className="text-[11px] font-medium text-[var(--text-secondary)]">Заметки о клиенте</span><textarea rows={3} className={fieldClass} value={details.notes} onChange={e=>setDetails(d=>({...d,notes:e.target.value}))}/></label>
      <button type="button" onClick={()=>void save()} className="w-full rounded bg-[var(--accent)] px-2 py-2 text-[var(--on-accent)] hover:bg-[var(--accent-hover)]">{saving?"Сохранение…":"Сохранить карточку"}</button>
    </fieldset><p role="status" className="text-[var(--muted)]">{status}</p>
  </div>;
}

function ContactPanelImpl({pinned,onTogglePin,email,emails,ownAddresses,accounts,convert,onClose,onSelect,onRequestCard}:{pinned?:boolean;onTogglePin?:()=>void;email:Email|null;emails:Email[];ownAddresses:string[];accounts:MailAccount[];convert:(header:unknown,login:string)=>Email;onClose:()=>void;onSelect:(email:Email)=>void;onRequestCard:(address:string)=>void}){
  const [invoiceError,setInvoiceError]=useState("");
  const [tab,setTab]=useState<"contact"|"org"|"history"|"files"|"notes">("contact");
  const [expanded,setExpanded]=useState(false);
  useEffect(()=>{if(tab==="history"||tab==="files")setExpanded(true);},[tab]);
  const own=new Set(ownAddresses.map(a=>a.trim().toLowerCase()));
  const external=(e:Email)=>[...new Set([e.address,...(e.to??[]),...(e.cc??[])].map(a=>a.trim().toLowerCase()).filter(a=>a&&!own.has(a)))];
  const candidates=email?external(email):[];
  const [chosen,setChosen]=useState("");
  const address=candidates.includes(chosen)?chosen:candidates[0];
  const [organizations,setOrganizations]=useState<{inn:string;name:string|null;ogrn:string|null;address:string|null;contacts:string[];invoices:{number:string;date:string;total:number}[]}[]>([]);
  const [contactRefresh,setContactRefresh]=useState(0);
  const needsOrganizations=Boolean(address)&&(tab==="org"||tab==="notes");
  useEffect(()=>{setOrganizations([]);},[address]);
  useEffect(()=>{
    if(!needsOrganizations)return;
    let active=true;
    const load=()=>void invoke<{inn:string;name:string|null;ogrn:string|null;address:string|null;contacts:string[];invoices:{number:string;date:string;total:number}[]}[]>("crm_contact",{address}).then(v=>{
      if(!active)return;
      setOrganizations(old=>JSON.stringify(old)===JSON.stringify(v)?old:v);
    }).catch(()=>{});
    load();
    const timer=setInterval(()=>{if(document.visibilityState==="visible")load();},60000);
    const onFocus=()=>{if(document.visibilityState==="visible")load();};
    window.addEventListener("focus",onFocus);
    document.addEventListener("visibilitychange",onFocus);
    return()=>{active=false;clearInterval(timer);window.removeEventListener("focus",onFocus);document.removeEventListener("visibilitychange",onFocus);};
  },[address,needsOrganizations,contactRefresh]);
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
  const tabs:[typeof tab,string][]=[["contact","Контакт"],["org","Организация"],["history","История"],["files","Документы"],["notes","Заметки"]];

  return <aside aria-label="Карточка клиента" className="flex h-full w-full min-w-0 shrink-0 flex-col overflow-hidden border-l border-[var(--border)] bg-[var(--list)] text-[var(--text)]">
    <header className="flex h-11 shrink-0 items-center gap-1 border-b border-[var(--border)] px-3 text-sm font-medium">
      <span className="mr-auto truncate">Карточка клиента</span>
      <button type="button" title={pinned?"Открепить панель":"Закрепить панель"} aria-label={pinned?"Открепить панель":"Закрепить панель"} aria-pressed={!!pinned} onClick={onTogglePin} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]">{pinned?<PinOff size={15}/>:<Pin size={15}/>}</button>
      <button type="button" title="Скрыть панель" aria-label="Скрыть панель" onClick={onClose} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><X size={15}/></button>
    </header>
    {!email?<div className="p-5 text-center text-sm text-[var(--muted)]"><UserRound className="mx-auto mb-3" size={28}/>Выберите письмо</div>:<>
      <div role="tablist" aria-label="Разделы карточки" className="flex shrink-0 overflow-x-auto border-b border-[var(--border)] text-[11px]">
        {tabs.map(([id,label])=><button key={id} type="button" role="tab" aria-selected={tab===id} onClick={()=>setTab(id)} className={`shrink-0 border-b-2 px-2.5 py-2 ${tab===id?"border-[var(--accent)] text-[var(--text)]":"border-transparent text-[var(--muted)] hover:text-[var(--text)]"}`}>{label}</button>)}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
        {tab==="contact"&&<>
          <div className="flex flex-col items-center gap-1.5 border-b border-[var(--border)] p-3 text-center">
            <div className="flex h-12 w-12 items-center justify-center rounded-full text-base font-semibold text-white" style={{backgroundColor:email.color}}>{(name??"?").slice(0,2).toUpperCase()}</div>
            <div className="max-w-full break-words text-sm font-semibold">{name??"Нет внешнего участника"}</div>
            <div className="flex max-w-full items-center gap-1 text-xs text-[var(--muted)]"><span className="min-w-0 break-all">{address??"Адрес не определён"}</span>{address&&<CopyButton value={address} label="Email"/>}</div>
            <span className="text-[11px] text-[var(--muted)]">Внешний участник переписки</span>
            {candidates.length>1&&<select aria-label="Участник переписки" value={address} onChange={e=>setChosen(e.target.value)} className="w-full rounded bg-[var(--input)] p-1.5 text-xs">{candidates.map(a=><option key={a}>{a}</option>)}</select>}
          </div>
          {address?<ContactDetailsEditor key={`details:${address}`} address={address}/>:<p className="p-3 text-xs text-[var(--muted)]">В письме не найден внешний адрес.</p>}
        </>}

        {tab==="org"&&<div className="space-y-3 p-3 text-xs">
          {!address&&<p className="text-[var(--muted)]">Выберите письмо с внешним участником.</p>}
          {address&&organizations.length>0&&organizations.map(o=><div key={o.inn} className="space-y-1.5 rounded-[var(--radius-md)] border border-[var(--border)] p-3">
            <div className="text-sm font-medium">{o.name??"Организация"}</div>
            <div className="flex items-center gap-1">ИНН: <span className="font-mono">{o.inn}</span><CopyButton value={o.inn} label="ИНН"/></div>
            {o.ogrn&&<div>ОГРН: {o.ogrn}</div>}
            {o.address&&<div className="text-[var(--muted)]">{o.address}</div>}
            {o.contacts.length>0&&<div><h4 className="mt-2 text-[11px] font-medium text-[var(--text-secondary)]">Контакты</h4>{Array.from(new Set(o.contacts)).map(c=><div key={c} className="flex items-center gap-1"><span className="min-w-0 flex-1 break-all">{c}</span><CopyButton value={c} label="Контакт"/></div>)}</div>}
            {o.invoices.length>0&&<div><h4 className="mt-2 text-[11px] font-medium text-[var(--text-secondary)]">Выставленные счета</h4>{o.invoices.map((i,n)=><button type="button" key={n} className="block w-full border-t border-[var(--border)] py-2 text-left hover:bg-[var(--hover)]" onClick={async()=>{setInvoiceError("");try{const entry=await invoke<Entry|null>("crm_invoice_mail",{inn:o.inn,number:i.number,accounts});if(entry)onSelect(convert(entry.header,entry.login));else setInvoiceError("Исходное письмо не найдено");}catch(e){setInvoiceError(String(e));}}}>{i.number} · {i.date}<div>{(i.total/100).toLocaleString("ru-RU")} ₽</div></button>)}</div>}
            {invoiceError&&<p role="status" className="text-[var(--error)]">{invoiceError}</p>}
          </div>)}
          {address&&!organizations.length&&<>
            <p className="text-[var(--muted)]">Организация пока не определена.</p>
            <button type="button" className="w-full rounded border border-[var(--border)] px-3 py-2 text-[var(--accent)] hover:bg-[var(--hover)]" onClick={()=>onRequestCard(address)}>Запросить карточку организации</button>
            <ManualLink key={`link:${address}`} address={address} onChanged={()=>setContactRefresh(v=>v+1)}/>
          </>}
        </div>}

        {tab==="history"&&<div className="min-w-0">
          <p className="px-3 py-2 text-[11px] text-[var(--muted)]">Письма участника из локального архива</p>
          {history.map(e=><button type="button" key={JSON.stringify([e.account,e.remote])} onClick={()=>onSelect(e)} className="block w-full border-b border-[var(--border)] px-3 py-2.5 text-left hover:bg-[var(--hover)]"><span className="flex items-center gap-2 text-[11px] text-[var(--muted)]"><Mail size={12}/>{e.date}</span><span className="mt-1 block truncate text-sm font-medium">{e.subject}</span><span className="mt-0.5 line-clamp-2 text-xs text-[var(--muted)]">{e.preview}</span></button>)}
          {pages.error&&<p role="alert" className="p-3 text-xs text-[var(--error)]">Не удалось загрузить историю: {pages.error}</p>}
          {pages.loading&&<p role="status" className="p-3 text-xs text-[var(--muted)]">Загрузка…</p>}
          {!pages.loading&&!pages.error&&history.length===0&&<p className="p-3 text-xs text-[var(--muted)]">В локальном архиве нет писем этого участника.</p>}
          {pages.hasMore&&!pages.loading&&<button type="button" className="w-full p-3 text-xs text-[var(--accent)] hover:bg-[var(--hover)]" onClick={()=>void pages.loadMore()}>Загрузить ещё</button>}
        </div>}

        {tab==="files"&&<div className="min-w-0">
          <p className="px-3 py-2 text-[11px] text-[var(--muted)]">Вложения из локального индекса переписки</p>
          {files.length>0?files.map(({email:e,file},i)=><button type="button" key={i} onClick={()=>onSelect(e)} className="flex w-full items-center gap-2 border-b border-[var(--border)] p-3 text-left hover:bg-[var(--hover)]"><Paperclip size={15} className="shrink-0 text-[var(--muted)]"/><span className="min-w-0"><span className="block truncate text-xs">{file.filename}</span><span className="block truncate text-[11px] text-[var(--muted)]">{e.subject}</span></span></button>):!filesLoading&&<p className="p-3 text-xs text-[var(--muted)]">В загруженной части истории нет сведений о вложениях.</p>}
          {filesLoading&&<p role="status" className="p-3 text-xs text-[var(--muted)]">Загрузка вложений…</p>}
          {filesError&&<p role="alert" className="p-3 text-xs text-[var(--error)]">Ошибка загрузки вложений: {filesError}</p>}
          {pages.error&&<p role="alert" className="p-3 text-xs text-[var(--error)]">Не удалось загрузить историю: {pages.error}</p>}
          {pages.hasMore&&!pages.loading&&<button type="button" className="w-full p-3 text-xs text-[var(--accent)] hover:bg-[var(--hover)]" onClick={()=>void pages.loadMore()}>Загрузить ещё</button>}
        </div>}

        {tab==="notes"&&<div className="p-3 text-xs">
          {organizations[0]?<OrganizationNotes key={organizations[0].inn} inn={organizations[0].inn}/>:<p className="text-[var(--muted)]">Заметки об организации появятся после определения ИНН. Заметки о клиенте доступны во вкладке «Контакт».</p>}
        </div>}
      </div>
    </>}
  </aside>;
}

function OrganizationNotes({inn}:{inn:string}){
 const [notes,setNotes]=useState("");
 const [ready,setReady]=useState(false);
 const [status,setStatus]=useState("");
 const key="organization-notes:"+inn;
 useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key}).then(v=>{if(active){setNotes(v??"");setReady(true);}}).catch(e=>{if(active)setStatus(String(e));});return()=>{active=false;};},[key]);
 return <div className="space-y-2"><h4 className="text-[11px] font-medium text-[var(--text-secondary)]">Мои заметки об организации</h4><textarea disabled={!ready} rows={5} value={notes} onChange={e=>{setNotes(e.target.value);setStatus("");}} className="w-full rounded border border-[var(--border)] bg-[var(--input)] p-2"/><button type="button" disabled={!ready} onClick={async()=>{try{await invoke("save_setting",{key,payload:notes});setStatus("Сохранено");}catch(e){setStatus(String(e));}}} className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-40">Сохранить заметки</button><span role="status" className="ml-2 text-[var(--muted)]">{status}</span></div>;
}

function ManualLink({address,onChanged}:{address:string;onChanged?:()=>void}){
 const [inn,setInn]=useState("");
 const [status,setStatus]=useState("");
 return <div className="space-y-2 rounded-[var(--radius-md)] border border-[var(--border)] p-3 text-xs"><label className="block">Привязать организацию по ИНН<input className="mt-1 w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" inputMode="numeric" value={inn} onChange={e=>setInn(e.target.value.replace(/\D/g,"").slice(0,12))}/></label><button type="button" disabled={![10,12].includes(inn.length)} onClick={async()=>{try{await invoke("crm_link_contact",{address,inn});setStatus("Привязано. Карточка обновится автоматически.");onChanged?.();}catch(e){setStatus(String(e));}}} className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-40">Привязать</button><p role="status">{status}</p></div>;
}

export default memo(ContactPanelImpl);
