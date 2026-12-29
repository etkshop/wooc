"use client";
import { memo, useState, useEffect, useLayoutEffect, useRef } from "react";
import { X, Paperclip, UserRound, Pin, PinOff, Copy, Check, ExternalLink, Pencil, Plus, Trash2, Ban } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useMailPages } from "../useMailPages";
import type { MailAccount, InboxCursor, Page } from "../mailPages";
import type { Email, AttachmentInfo } from "./EmailList";
import { useDialogs } from "./Dialogs";
import { InvoicePaymentPanel, type InvoicePayment } from "./PaymentImportPanel";

type ContactDetails={phone:string;mobile:string;organization:string;notes:string;tags:string[]};
const emptyDetails=():ContactDetails=>({phone:"",mobile:"",organization:"",notes:"",tags:[]});
type CrmPhone={id:number;phone:string;normalized:string;ext:string|null;label:string};
type NoteDto={id:number;entityType:string;entityId:number;body:string;createdAt:number;updatedAt:number};
type OrgRef={id:number;inn:string;name:string|null};
type Manager={id:number;name:string;email:string|null;phone:string|null;note:string;active:boolean};
type OrganizationDetail={id:number;inn:string;kpp:string|null;ogrn:string|null;name:string|null;shortName:string|null;legalAddress:string|null;actualAddress:string|null;region:string|null;city:string|null;federalDistrict:string|null;website:string|null;serviceRegion:string|null;notes:string|null;manager:Manager|null;phones:CrmPhone[];emails:string[];domains:string[];branches:{id:number;kpp:string|null;name:string|null;address:string|null;region:string|null;city:string|null}[];contacts:{id:number;email:string;name:string|null;position:string|null}[];noteItems:NoteDto[]};
type ContactDetail={id:number;email:string;name:string|null;firstName:string|null;lastName:string|null;middleName:string|null;position:string|null;department:string|null;notes:string|null;emails:{email:string;isPrimary:boolean}[];phones:CrmPhone[];organizations:OrgRef[];noteItems:NoteDto[]};
type ReviewItem={id:number;kind:string;email?:string|null;inn?:string|null;kpp?:string|null;organizationId?:number|null;contactId?:number|null;confidence?:number;payload?:Record<string,unknown>};
type ContactPanelCard={address:string;contact:ContactDetail|null;organizations:OrganizationDetail[];candidates:OrgRef[];suspectOrganizations:OrgRef[];quarantinedOrganizations:OrgRef[];reviewItems:ReviewItem[]};
type OrgList={items:{id:number;inn:string;name:string|null;city?:string|null;region?:string|null}[]};

const cleanLines=(s:string)=>s.split(/\r?\n/).map(v=>v.trim()).filter(Boolean);
const fmtTime=(v?:number|null)=>v?new Date(v*1000).toLocaleString("ru-RU",{day:"2-digit",month:"2-digit",hour:"2-digit",minute:"2-digit"}):"";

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

function CardField({label,value,copy=true}:{label:string;value:string;copy?:boolean}){
  if(!value.trim())return null;
  return <div className="flex min-w-0 items-start gap-2 py-1"><span className="w-16 shrink-0 pt-0.5 text-[11px] text-[var(--muted)]">{label}</span><span className="min-w-0 flex-1 break-words leading-5">{value}</span>{copy&&<CopyButton value={value} label={label}/>}</div>;
}
function CardDisclosure({title,children}:{title:string;children:React.ReactNode}){
  return <details className="border-t border-[var(--border)]"><summary className="cursor-pointer rounded py-2 font-medium hover:text-[var(--accent)]">{title}</summary><div className="pb-2">{children}</div></details>;
}
const reviewLabels:Record<string,string>={ambiguous_domain:"Домен связан с несколькими организациями",ambiguous_organization:"Неоднозначная организация",contact_organization:"Проверить связь контакта с организацией",branch_candidate:"Проверить филиал",new_organization:"Новая организация",existing_organization:"Уточнить реквизиты организации"};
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

function NotePreview({title,notes,legacyKey,onOpen}:{title:string;notes:string[];legacyKey?:string;onOpen:()=>void}){
  const [legacy,setLegacy]=useState("");
  useEffect(()=>{
    let active=true;
    setLegacy("");
    if(legacyKey)void invoke<string|null>("load_setting",{key:legacyKey}).then(raw=>{
      if(!active||!raw)return;
      if(legacyKey.startsWith("contact-details:")){
        try{const parsed=JSON.parse(raw);setLegacy(typeof parsed.notes==="string"?parsed.notes:"");}catch{}
      }else setLegacy(raw);
    }).catch(()=>{});
    return()=>{active=false;};
  },[legacyKey]);
  const items=[...new Set([...notes,legacy].map(v=>v.trim()).filter(Boolean))];
  if(!items.length)return null;
  return <section className="space-y-1.5 rounded border border-[var(--border)] bg-[var(--selected)] px-2.5 py-2 text-xs">
    <button type="button" onClick={onOpen} className="flex w-full items-center justify-between gap-2 text-left font-medium"><span>{title}</span><Pencil size={12} className="shrink-0 text-[var(--muted)]"/></button>
    {items.slice(0,2).map(body=><p key={body} className="line-clamp-3 whitespace-pre-wrap break-words leading-relaxed">{body}</p>)}{(items.length>2||items.some(body=>body.length>180||body.split("\n").length>3))&&<button type="button" onClick={onOpen} className="text-[var(--accent)] hover:underline">Все заметки ({items.length}) →</button>}
  </section>;
}

function PanelNotes({entityType,entityId,notes,onChanged}:{entityType:"organization"|"contact";entityId:number;notes:NoteDto[];onChanged:()=>void}){
  const dialogs=useDialogs();
  const [body,setBody]=useState("");
  const [editing,setEditing]=useState<number|null>(null);
  const [busy,setBusy]=useState(false);
  const lock=useRef(false);
  async function save(){
    if(lock.current||!body.trim())return;
    lock.current=true;setBusy(true);
    try{if(editing==null)await invoke("crm_add_note",{entityType,entityId,body:body.trim()});else await invoke("crm_update_note",{id:editing,body:body.trim()});setBody("");setEditing(null);onChanged();}
    catch(e){dialogs.notify(String(e),"error");}
    finally{lock.current=false;setBusy(false);}
  }
  async function remove(id:number){
    if(lock.current)return;
    lock.current=true;setBusy(true);
    try{if(!await dialogs.confirm({title:"Удалить заметку?",message:"Заметка будет удалена из CRM.",confirmLabel:"Удалить",danger:true}))return;await invoke("crm_delete_note",{id});if(editing===id){setEditing(null);setBody("");}onChanged();}
    catch(e){dialogs.notify(String(e),"error");}
    finally{lock.current=false;setBusy(false);}
  }
  return <div className="space-y-2">
    <form className="space-y-1.5" onSubmit={e=>{e.preventDefault();void save();}}>
      <textarea aria-label={editing==null?"Новая заметка":"Редактировать заметку"} rows={2} placeholder="Важная информация или условия…" className="w-full resize-y rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-xs" value={body} disabled={busy} onChange={e=>setBody(e.target.value)} onKeyDown={e=>{if((e.metaKey||e.ctrlKey)&&e.key==="Enter"){e.preventDefault();void save();}}}/>
      <div className="flex items-center justify-end gap-2">{editing!=null&&<button type="button" disabled={busy} onClick={()=>{setBody("");setEditing(null);}} className="text-[var(--muted)] hover:underline">Отмена</button>}<button type="submit" disabled={busy||!body.trim()} className="rounded bg-[var(--accent)] px-2 py-1 text-[var(--on-accent)] disabled:opacity-40">{editing==null?"Добавить заметку":"Сохранить изменения"}</button></div>
    </form>
    {!notes.length&&<p className="text-[var(--muted)]">Заметок пока нет.</p>}
    <div className="divide-y divide-[var(--border)]">{notes.map(n=><article key={n.id} className="space-y-1 py-2 text-xs">
      <p className="whitespace-pre-wrap break-words leading-relaxed">{n.body}</p>
      <div className="flex items-center gap-2"><span className="mr-auto text-[10px] text-[var(--muted)]">{fmtTime(n.createdAt)}{n.updatedAt>n.createdAt?` · изм. ${fmtTime(n.updatedAt)}`:""}</span><button type="button" disabled={busy} title="Изменить заметку" aria-label="Изменить заметку" className="rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>{setEditing(n.id);setBody(n.body);}}><Pencil size={12}/></button><button type="button" disabled={busy} title="Удалить заметку" aria-label="Удалить заметку" className="rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--error)]" onClick={()=>void remove(n.id)}><Trash2 size={12}/></button></div>
    </article>)}</div>
  </div>;
}

function ContactPanelImpl({onExportRemote,onOpenConversation,pinned,onTogglePin,email,emails,ownAddresses,accounts,convert,onClose,onSelect,onRequestCard,onOpenCrm,onPrepareDocuments,onOpenMail}:{onExportRemote?:(email:Email,section:string,preview?:boolean)=>Promise<boolean>;onOpenConversation?:(address:string)=>void;onOpenMail?:(login:string,header:unknown)=>void;onPrepareDocuments:(emailId:number)=>Promise<string>;pinned?:boolean;onTogglePin?:()=>void;email:Email|null;emails:Email[];ownAddresses:string[];accounts:MailAccount[];convert:(header:unknown,login:string)=>Email;onClose:()=>void;onSelect:(email:Email)=>void;onRequestCard:(address:string)=>void;onOpenCrm?:(target:{tab:"orgs"|"contacts";id?:number})=>void}){
  const dialogs=useDialogs();
  const [tab,setTab]=useState<"overview"|"contact"|"org"|"files"|"notes">("overview");
  const expanded=tab==="files";
  const own=new Set(ownAddresses.map(a=>a.trim().toLowerCase()));
  const external=(e:Email)=>[...new Set([e.address,...(e.to??[]),...(e.cc??[])].map(a=>a.trim().toLowerCase()).filter(a=>a&&!own.has(a)))];
  const candidates=email?external(email):[];
  const [chosen,setChosen]=useState("");
  const address=candidates.includes(chosen)?chosen:candidates[0];
  const [contactRefresh,setContactRefresh]=useState(0);
  const [loadedCard,setCard]=useState<ContactPanelCard|null>(null);
  // Never render the previous participant’s organization while a new IPC request is pending.
  const card=loadedCard&&loadedCard.address.trim().toLowerCase()===address?loadedCard:null;
  const [cardLoading,setCardLoading]=useState(false);
  const [cardError,setCardError]=useState("");
  const [linkQuery,setLinkQuery]=useState("");
  const [linkResult,setLinkResult]=useState<{address:string;query:string;items:OrgList["items"]}|null>(null);
  const linkResults=linkResult&&linkResult.address===address&&linkResult.query===linkQuery.trim()?linkResult.items:[];
  const searchVersion=useRef(0);
  useLayoutEffect(()=>{searchVersion.current+=1;},[address,linkQuery]);
  const [editing,setEditing]=useState(false);
  const [editForm,setEditForm]=useState({name:"",position:"",notes:"",emails:"",phones:""});
  const [reviewChoice,setReviewChoice]=useState<Record<number,string>>({});
  useEffect(()=>{setCard(null);setEditing(false);setLinkQuery("");setLinkResult(null);setReviewChoice({});},[address]);
  const reloadCard=()=>setContactRefresh(v=>v+1);
  useEffect(()=>{
    if(!address){setCard(null);setCardLoading(false);setCardError("");return;}
    let active=true;
    setCardLoading(true);setCardError("");
    void invoke<ContactPanelCard>("crm_contact_card",{address}).then(v=>{if(active)setCard(v);}).catch(e=>{if(active)setCardError(String(e));}).finally(()=>{if(active)setCardLoading(false);});
    return()=>{active=false;};
  },[address,contactRefresh]);
  const [documentState,setDocumentState]=useState("");
  const [documentAttempt,setDocumentAttempt]=useState(0);
  const remote=email?.remote;
  const hasDocuments=Boolean(email?.attachments?.some(a=>/\.(docx?|pdf|xlsx?)$/i.test(a.filename)));
  const emailId=email?.id;
  const documentKey=remote&&hasDocuments&&email?.bodyPending===false?JSON.stringify([email?.account,remote.folder,remote.validity,remote.uid,address]):"";
  const unresolved=Boolean(address&&card&&card.address===address&&card.organizations.length===0);
  useEffect(()=>{
    if(!address)return;
    let active=true;let off:(()=>void)|undefined;
    void listen<string[]>("crm-client-resolved",({payload})=>{if(active&&payload.includes(address))setContactRefresh(v=>v+1);}).then(fn=>{if(active){off=fn;}else fn();}).catch(console.error);
    return()=>{active=false;off?.();};
  },[address]);
  useEffect(()=>{
    setDocumentState("");
    if(!documentKey||!unresolved||emailId===undefined)return;
    let active=true;
    let timer:ReturnType<typeof setTimeout>|undefined;
    const run=()=>{
      setDocumentState("working");
      void onPrepareDocuments(emailId).then(state=>{
        if(!active)return;
        setDocumentState(state);
        setContactRefresh(v=>v+1);
        if(state==="pending"||state==="deferred")timer=setTimeout(run,2000);
      }).catch(error=>{if(active)setDocumentState("error: "+String(error));});
    };
    run();
    return()=>{active=false;if(timer!==undefined)clearTimeout(timer);};
  },[documentKey,unresolved,emailId,documentAttempt,onPrepareDocuments]);
  const contactId=card?.contact?.id;
  useEffect(()=>{
    if(!card?.contact){setEditing(false);return;}
    setEditForm({name:card.contact.name??"",position:card.contact.position??"",notes:card.contact.notes??"",emails:card.contact.emails.map(e=>e.email).join("\n"),phones:card.contact.phones.map(p=>p.phone).join("\n")});
  },[card?.contact]);
  const [documentScope,setDocumentScope]=useState<"contact"|"organization">("contact");
  useEffect(()=>setDocumentScope("contact"),[address]);
  const [documentRevision,setDocumentRevision]=useState(0);
  const documentOrg=card?.organizations.length===1&&!card.suspectOrganizations?.length&&!card.quarantinedOrganizations?.length?card.organizations[0]:null;
  const effectiveDocumentScope=documentScope==="organization"&&documentOrg?"organization":"contact";
  type Entry={login:string;header:{folder:string;validity:number;uid:number}};
  const pages=useMailPages<Entry,InboxCursor>(JSON.stringify([expanded,address,contactId,effectiveDocumentScope,documentOrg?.id,accounts,documentRevision]),cursor=>{
    if(!expanded||!address)return Promise.resolve({items:[],next_cursor:null});
    if(effectiveDocumentScope==="organization"&&documentOrg)return invoke<Page<Entry,InboxCursor>>("crm_organization_history_page",{accounts,organizationId:documentOrg.id,cursor,limit:60});
    if(contactId)return invoke<Page<Entry,InboxCursor>>("crm_contact_history_page",{accounts,contactId,cursor,limit:60});
    return invoke<Page<Entry,InboxCursor>>("contact_history_page",{accounts,address,cursor,limit:60});
  },e=>JSON.stringify([e.login,e.header.folder,e.header.validity,e.header.uid]));
  const history=address&&expanded?pages.items.map(({login,header})=>emails.find(e=>e.account===login&&e.remote?.folder===header.folder&&e.remote.validity===header.validity&&e.remote.uid===header.uid)??convert(header,login)):[];

  const localName=email&&address===email.address.trim().toLowerCase()?email.sender:address;
  const displayName=card?.contact?.name||localName;
  type FileEntry={login:string;folder:string;validity:number;uid:number;files:AttachmentInfo[];classifications?:DocumentKind[]};
  const [indexedFiles,setIndexedFiles]=useState<Record<string,FileEntry>>({});
  const fileCache=useRef<Record<string,FileEntry>>({});
  const [filesLoading,setFilesLoading]=useState(false);
  const [filesError,setFilesError]=useState("");
  const locationKey=JSON.stringify(pages.items.map(({login,header})=>({login,folder:header.folder,validity:header.validity,uid:header.uid})));
  const accountKey=JSON.stringify(accounts);
  const scope=JSON.stringify([address,accountKey,effectiveDocumentScope,documentOrg?.id,documentRevision,contactId]);
  useLayoutEffect(()=>{
    fileCache.current={};
    setIndexedFiles({});
    setFilesLoading(false);
    setFilesError("");
  },[scope]);
  useEffect(()=>{
    if(!expanded||tab!=="files"||!address){setFilesLoading(false);return;}
    let active=true;
    const locations=(JSON.parse(locationKey) as Omit<FileEntry,"files"|"classifications">[]).filter(e=>!Object.prototype.hasOwnProperty.call(fileCache.current,JSON.stringify([e.login,e.folder,e.validity,e.uid])));
    const load=async()=>{
      setFilesError("");
      if(!locations.length){setFilesLoading(false);return;}
      setFilesLoading(true);
      try{
        for(let i=0;i<locations.length;i+=100){
          const entries=await invoke<FileEntry[]>("contact_history_attachments",{accounts:JSON.parse(accountKey),locations:locations.slice(i,i+100)});
          if(!active)return;
          for(const e of entries)fileCache.current[JSON.stringify([e.login,e.folder,e.validity,e.uid])]=e;
          setIndexedFiles({...fileCache.current});
        }
      }catch(error){if(active)setFilesError(String(error));}
      finally{if(active)setFilesLoading(false);}
    };
    void load();
    return()=>{active=false;};
  },[expanded,tab,address,locationKey,accountKey,scope]);
  const files=history.flatMap(e=>{
    const indexed=e.remote?indexedFiles[JSON.stringify([e.account,e.remote.folder,e.remote.validity,e.remote.uid])]:undefined;
    // Hydrated messages can include images or verified local-Sent parts.
    // Classifications are joined only on the exact local attachment ID.
    const available=e.attachments?.length?e.attachments:indexed?.files??[];
    return available.map(file=>({email:e,file,classification:file.id==null?undefined:indexed?.classifications?.find(k=>k.attachment_id===file.id)}));
  });

  async function ensureContact():Promise<number|null>{
    if(!address)return null;
    if(card?.contact)return card.contact.id;
    try{
      const c=await invoke<ContactDetail>("crm_create_contact",{input:{emails:[address],name:localName&&localName!==address?localName:null}});
      reloadCard();return c.id;
    }catch(e){await dialogs.alert({title:"Не удалось создать контакт",message:String(e),tone:"error"});return null;}
  }
  async function createContact(){
    if(card?.contact){dialogs.notify("Контакт уже создан","info");return;}
    await ensureContact();
  }
  async function createOrganization(){
    if(!address)return;
    const inn=await dialogs.promptText({title:"Создать организацию",message:"Укажите ИНН организации для привязки к контакту.",label:"ИНН",validate:v=>/^\d{10}(\d{2})?$/.test(v.trim())?null:"Введите ИНН из 10 или 12 цифр"});
    if(!inn)return;
    const orgName=await dialogs.promptText({title:"Название организации",label:"Название"});
    if(orgName===null)return;
    try{
      let orgId:number;
      try{orgId=(await invoke<{id:number}>("crm_create_organization",{input:{inn:inn.trim(),name:orgName.trim()||null}})).id;}
      catch(e){
        const res=await invoke<OrgList>("crm_list_organizations",{filter:{query:inn.trim(),limit:10}});
        const found=res.items.find(o=>o.inn===inn.trim());
        if(!found)throw e;
        orgId=found.id;
      }
      const cid=card?.contact?.id??await ensureContact();
      if(cid)await invoke("crm_link_contact_organization",{contactId:cid,organizationId:orgId});
      reloadCard();dialogs.notify("Организация привязана","success");
    }catch(e){await dialogs.alert({title:"Не удалось создать организацию",message:String(e),tone:"error"});}
  }
  async function searchOrganizations(){
    if(!address||!linkQuery.trim())return;
    const query=linkQuery.trim(),version=++searchVersion.current;
    try{const res=await invoke<OrgList>("crm_list_organizations",{filter:{query,limit:20}});if(version===searchVersion.current)setLinkResult({address,query,items:res.items});}
    catch(e){if(version===searchVersion.current)dialogs.notify(String(e),"error");}
  }
  async function linkOrganization(orgId:number){
    const cid=card?.contact?.id??await ensureContact();
    if(!cid)return;
    try{await invoke("crm_link_contact_organization",{contactId:cid,organizationId:orgId});setLinkQuery("");setLinkResult(null);reloadCard();dialogs.notify("Организация привязана","success");}
    catch(e){dialogs.notify(String(e),"error");}
  }
  async function unlinkEmployee(contactId:number,organizationId:number,name:string){
    if(!await dialogs.confirm({title:"Отвязать контакт?",message:`Контакт «${name}» останется в CRM, но больше не будет автоматически привязываться к этой организации. Переписка не удаляется.`,confirmLabel:"Отвязать"}))return;
    try{await invoke("crm_unlink_contact_organization",{contactId,organizationId});reloadCard();dialogs.notify("Связь удалена","success");}
    catch(e){dialogs.notify(String(e),"error");}
  }
  async function saveContact(){
    if(!card?.contact)return;
    try{
      await invoke("crm_update_contact",{id:card.contact.id,input:{name:editForm.name.trim()||null,position:editForm.position.trim()||null,notes:editForm.notes.trim()||null,emails:cleanLines(editForm.emails),phones:cleanLines(editForm.phones)}});
      setEditing(false);reloadCard();dialogs.notify("Контакт сохранён","success");
    }catch(e){await dialogs.alert({title:"Не удалось сохранить контакт",message:String(e),tone:"error"});}
  }
  async function resolveReview(item:ReviewItem,action:"confirm"|"reject"){
    let organizationId:number|null=item.organizationId??null;
    if(action==="confirm"){
      const requiresOrg=["ambiguous_domain","ambiguous_organization","contact_organization","branch_candidate"].includes(item.kind);
      const chosenOrg=reviewChoice[item.id]?Number(reviewChoice[item.id]):organizationId;
      if(requiresOrg&&!chosenOrg){dialogs.notify("Выберите организацию для привязки","warning");return;}
      organizationId=chosenOrg;
    }
    try{await invoke("crm_resolve_review_item",{id:item.id,action,organizationId,contactId:item.contactId??card?.contact?.id??null});reloadCard();}
    catch(e){await dialogs.alert({title:"Не удалось обработать элемент проверки",message:String(e),tone:"error"});}
  }

  const tabs:[typeof tab,string][]=[["overview","Обзор"],["org","Организация"],["contact","Контакт"],["files","Документы"],["notes","Заметки"]];

  return <aside aria-label="Карточка клиента" className="flex h-full w-full min-w-0 shrink-0 flex-col overflow-hidden border-l border-[var(--border)] bg-[var(--list)] text-[var(--text)]">
    <header className="flex h-11 shrink-0 items-center gap-1 border-b border-[var(--border)] px-3 text-sm font-medium">
      <span className="mr-auto truncate">Клиент</span>
      {address&&onOpenCrm&&<button type="button" title="Открыть полную карточку в CRM" aria-label="Открыть полную карточку в CRM" onClick={()=>onOpenCrm(tab==="contact"&&card?.contact?{tab:"contacts",id:card.contact.id}:card?.organizations[0]?{tab:"orgs",id:card.organizations[0].id}:card?.contact?{tab:"contacts",id:card.contact.id}:{tab:"orgs"})} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><ExternalLink size={15}/></button>}
      <button type="button" title={pinned?"Открепить панель":"Закрепить панель"} aria-label={pinned?"Открепить панель":"Закрепить панель"} aria-pressed={!!pinned} onClick={onTogglePin} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]">{pinned?<PinOff size={15}/>:<Pin size={15}/>}</button>
      <button type="button" title="Скрыть панель" aria-label="Скрыть панель" onClick={onClose} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><X size={15}/></button>
    </header>
    {!email?<div className="p-5 text-center text-sm text-[var(--muted)]"><UserRound className="mx-auto mb-3" size={28}/>Выберите письмо</div>:<>
      <div role="tablist" aria-label="Разделы карточки" className="flex shrink-0 flex-wrap border-b border-[var(--border)] text-[11px]">
        {tabs.map(([id,label])=><button key={id} type="button" role="tab" aria-selected={tab===id} onClick={()=>setTab(id)} className={`shrink-0 border-b-2 px-2.5 py-2 ${tab===id?"border-[var(--accent)] text-[var(--text)]":"border-transparent text-[var(--muted)] hover:text-[var(--text)]"}`}>{label}</button>)}
      </div>
      {candidates.length>1&&<div className="shrink-0 border-b border-[var(--border)] px-3 py-1.5"><select aria-label="Участник переписки" value={address} onChange={e=>setChosen(e.target.value)} className="w-full rounded bg-[var(--input)] p-1 text-xs">{candidates.map(a=><option key={a}>{a}</option>)}</select></div>}
      {address&&cardError&&<div role="alert" className="border-b border-[var(--border)] px-3 py-1.5 text-[11px] text-[var(--error)]">Не удалось загрузить карточку: {cardError}<button type="button" className="ml-2 underline" onClick={reloadCard}>Повторить</button></div>}
      <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
        {tab==="overview"&&<div className="space-y-3 p-3 text-xs">
          {cardLoading&&!card&&<p role="status" className="text-[var(--muted)]">Загрузка клиента…</p>}
          {card?.organizations.length===1?<section className="space-y-2">
            <div className="flex items-start gap-2"><div className="min-w-0 flex-1"><h3 className="break-words text-sm font-semibold">{card.organizations[0].shortName||card.organizations[0].name||card.organizations[0].inn}</h3><p className="mt-1 text-[var(--muted)]">{[card.organizations[0].manager?.name,[card.organizations[0].region,card.organizations[0].city].filter(Boolean).join(" · ")].filter(Boolean).join(" · ")}</p></div>{onOpenCrm&&<button type="button" aria-label="Открыть клиента" onClick={()=>onOpenCrm({tab:"orgs",id:card.organizations[0].id})} className="rounded p-1 hover:bg-[var(--hover)]"><ExternalLink size={14}/></button>}</div>
            <NotePreview key={card.organizations[0].inn} title="Индивидуальные условия" notes={[card.organizations[0].notes??"",...card.organizations[0].noteItems.map(n=>n.body)]} legacyKey={"organization-notes:"+card.organizations[0].inn} onOpen={()=>setTab("notes")}/>
          </section>:card&&<section className="rounded border border-[var(--border)] p-2"><p>{card.organizations.length>1?"У контакта несколько организаций.":"Организация пока не определена."}</p><button type="button" onClick={()=>setTab("org")} className="mt-1 text-[var(--accent)] hover:underline">Открыть связи и реквизиты →</button></section>}
          {address&&<section className="border-t border-[var(--border)] pt-2"><button type="button" onClick={()=>setTab("contact")} className="flex w-full items-center gap-2 text-left"><UserRound size={15}/><span className="min-w-0 flex-1"><strong className="block break-words">{displayName||address}</strong><span className="break-all text-[var(--muted)]">{address}</span></span></button>{card?.contact?.phones.slice(0,1).map(phone=><div key={phone.id} className="flex items-center gap-1">{phone.phone}<CopyButton value={phone.phone} label="телефон"/></div>)}</section>}
          {card?.organizations.length===1&&!card.suspectOrganizations?.length&&!card.quarantinedOrganizations?.length&&emailId!==undefined&&<MailContextHints key={JSON.stringify([card.organizations[0].id,emailId,contactRefresh])} orgId={card.organizations[0].id} emailId={emailId} onOpenMail={onOpenMail}/>}
          <div className="grid grid-cols-2 gap-1.5 border-t border-[var(--border)] pt-2">{address&&onOpenConversation&&<button type="button" onClick={()=>onOpenConversation(address)} className="rounded border border-[var(--border)] px-2 py-2 text-left hover:bg-[var(--hover)]">Переписка →</button>}{([["files","Документы"],["notes","Заметки"],["org","Реквизиты"]] as const).map(([id,label])=><button type="button" key={id} onClick={()=>setTab(id)} className="rounded border border-[var(--border)] px-2 py-2 text-left hover:bg-[var(--hover)]">{label} →</button>)}</div>
        </div>}
        {tab==="contact"&&<>
          <div className="flex items-start gap-2.5 border-b border-[var(--border)] px-3 py-3">
            <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white" style={{backgroundColor:email.color}}><UserRound size={15}/></div>
            <div className="min-w-0 flex-1">
              <div className="break-words text-sm font-medium">{displayName||address||"Нет внешнего участника"}</div>
              {address&&<div className="flex items-center gap-1 text-xs text-[var(--muted)]"><span className="min-w-0 break-all">{address}</span><CopyButton value={address} label="Email"/></div>}
              {card?.contact?.position&&<div className="break-words text-[11px] text-[var(--muted)]">{card.contact.position}</div>}
            </div>
            {card?.contact&&<button type="button" title={editing?"Отмена":"Редактировать контакт"} aria-label={editing?"Отмена":"Редактировать контакт"} className="shrink-0 rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>setEditing(v=>!v)}>{editing?<X size={14}/>:<Pencil size={14}/>}</button>}
          </div>
          {address&&!card?.contact&&!cardLoading&&<div className="px-3 py-2"><button type="button" className="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)]" onClick={()=>void createContact()}>Создать контакт</button></div>}
          {address&&cardLoading&&!card&&<p role="status" className="p-3 text-xs text-[var(--muted)]">Загрузка CRM-данных…</p>}
          {address&&card&&card.contact&&editing&&<div className="space-y-2 border-b border-[var(--border)] p-3 text-xs">
            {([["Имя","name"],["Должность","position"]] as const).map(([label,key])=><label key={key} className="block space-y-1"><span className="text-[var(--muted)]">{label}</span><input className="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5" value={editForm[key]} onChange={e=>setEditForm(f=>({...f,[key]:e.target.value}))}/></label>)}
            <label className="block space-y-1"><span className="text-[var(--muted)]">Email (по одному в строке)</span><textarea rows={2} className="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5" value={editForm.emails} onChange={e=>setEditForm(f=>({...f,emails:e.target.value}))}/></label>
            <label className="block space-y-1"><span className="text-[var(--muted)]">Телефоны</span><textarea rows={2} className="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5" value={editForm.phones} onChange={e=>setEditForm(f=>({...f,phones:e.target.value}))}/></label>
            <label className="block space-y-1"><span className="text-[var(--muted)]">Заметка</span><textarea rows={2} className="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5" value={editForm.notes} onChange={e=>setEditForm(f=>({...f,notes:e.target.value}))}/></label>
            <button type="button" className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)]" onClick={()=>void saveContact()}>Сохранить</button>
          </div>}
          {address&&card?.contact&&!editing&&<div className="space-y-2 px-3 py-2 text-xs">
            {card.contact.phones.length>0&&<section><h4 className="font-medium">Связь с клиентом</h4>{card.contact.phones.slice(0,1).map(phone=><CardField key={phone.id} label="Телефон" value={phone.phone}/>)}
              {card.contact.phones.length>1&&<CardDisclosure title={`Другие телефоны (${card.contact.phones.length-1})`}>{card.contact.phones.slice(1).map(phone=><CardField key={phone.id} label="Телефон" value={phone.phone}/>)}</CardDisclosure>}</section>}
            {card.contact.organizations.length>0&&<section className="border-t border-[var(--border)] pt-2"><h4 className="font-medium">Организация</h4>{card.contact.organizations.map(o=><button type="button" key={o.id} onClick={()=>setTab("org")} className="block w-full break-words py-1 text-left text-[var(--accent)] hover:underline">{o.name||`ИНН ${o.inn}`}</button>)}</section>}
            {card.contact.emails.some(e=>e.email.toLowerCase()!==address.toLowerCase())&&<CardDisclosure title="Другие адреса email">{card.contact.emails.filter(e=>e.email.toLowerCase()!==address.toLowerCase()).map(e=><CardField key={e.email} label="Email" value={e.email}/>)}</CardDisclosure>}
            {(card.contact.department||card.contact.firstName||card.contact.lastName||card.contact.middleName)&&<CardDisclosure title="Дополнительные сведения"><CardField label="ФИО" value={[card.contact.lastName,card.contact.firstName,card.contact.middleName].filter(Boolean).join(" ")} copy={false}/><CardField label="Отдел" value={card.contact.department??""} copy={false}/></CardDisclosure>}
            <NotePreview key={address} title="Заметки" notes={[card.contact.notes??"",...card.contact.noteItems.map(n=>n.body)]} legacyKey={`contact-details:${address}`} onOpen={()=>setTab("notes")}/>
          </div>}
          {address&&<div className="flex flex-wrap gap-1.5 border-t border-[var(--border)] px-3 py-2 text-xs">{onOpenConversation&&<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>onOpenConversation(address)}>Переписка</button>}<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>setTab("files")}>Документы</button><button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>setTab("notes")}>Заметки</button>{onOpenCrm&&<button type="button" className="rounded px-2 py-1 text-[var(--accent)] hover:bg-[var(--hover)]" onClick={()=>onOpenCrm(card?.contact?{tab:"contacts",id:card.contact.id}:{tab:"contacts"})}>Полная карточка →</button>}</div>}
        </>}

        {tab==="org"&&<div className="space-y-3 p-3 text-xs">
          {!address&&<p className="text-[var(--muted)]">Выберите письмо с внешним участником.</p>}
          
          {address&&card?.suspectOrganizations?.map(o=><div key={o.id} role="status" className="space-y-2 rounded border border-[var(--border)] p-3">
            <div className="font-medium text-[var(--warning)]">Сомнительная связь с организацией</div>
            <div>{o.name||`ИНН ${o.inn}`}</div>
            <p className="text-[var(--muted)]">ИНН {o.inn} совпадает с автоматически извлечённым телефоном. Автопривязка отключена до проверки реквизитов.</p>
            <div className="flex flex-wrap gap-2">{onOpenCrm&&<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>onOpenCrm({tab:"orgs",id:o.id})}>Проверить организацию</button>}{card.contact&&<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>void unlinkEmployee(card.contact!.id,o.id,card.contact!.name||card.contact!.email)}>Отвязать контакт</button>}</div>
          </div>)}
          {address&&card?.quarantinedOrganizations?.map(o=><div key={o.id} role="status" className="space-y-2 rounded border border-[var(--border)] p-3">
            <div className="font-medium text-[var(--warning)]">Связь требует проверки</div>
            <div>{o.name||`ИНН ${o.inn}`}</div>
            <p className="text-[var(--muted)]">Ранее контакт был привязан к организации с большим количеством неподтверждённых адресов. Связь временно исключена из CRM и назначения менеджера.</p>
            <div className="flex flex-wrap gap-2">{onOpenCrm&&<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>onOpenCrm({tab:"orgs",id:o.id})}>Проверить организацию</button>}<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={async()=>{if(await dialogs.confirm({title:"Подтвердить связь?",message:"Подтвердите, что контакт действительно относится к этой организации.",confirmLabel:"Подтвердить"}))await linkOrganization(o.id);}}>Подтвердить связь</button>{card.contact&&<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>void unlinkEmployee(card.contact!.id,o.id,card.contact!.name||card.contact!.email)}>Отвязать контакт</button>}</div>
          </div>)}
          {address&&card?.organizations.map(o=><div key={o.id} className="space-y-2 border-b border-[var(--border)] pb-3">
            <div className="flex items-start gap-1">
              <div className="min-w-0 flex-1"><div className="text-sm font-medium">{o.shortName||o.name||`ИНН ${o.inn}`}</div>{o.manager&&<div className="text-[11px] text-[var(--muted)]">Ответственный: {o.manager.name}</div>}{!o.manager&&<div className="text-[11px] text-[var(--muted)]">Ответственный не назначен</div>}<div className="text-[11px] text-[var(--muted)]">{[...new Set([o.region,o.city].filter(Boolean))].join(" · ")}</div></div>
              {onOpenCrm&&<button type="button" title="Открыть карточку организации" aria-label="Открыть карточку организации" className="rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={()=>onOpenCrm({tab:"orgs",id:o.id})}><ExternalLink size={13}/></button>}
            </div>
            <CardField label="ИНН" value={o.inn}/>{o.phones[0]&&<CardField label="Телефон" value={o.phones[0].phone}/>}
            <NotePreview key={o.inn} title="Индивидуальные условия и заметки" notes={[o.notes??"",...o.noteItems.map(n=>n.body)]} legacyKey={`organization-notes:${o.inn}`} onOpen={()=>setTab("notes")}/>
            <div className="flex flex-wrap gap-1.5 border-t border-[var(--border)] pt-2">
              <button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>setTab("notes")}>Заметки</button>
              {onOpenCrm&&<button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>onOpenCrm({tab:"orgs",id:o.id})}>Карточка и документы</button>}
            </div>
            <CardDisclosure title="Реквизиты и адреса">
              <CardField label="Название" value={o.name??""}/><CardField label="ИНН" value={o.inn}/><CardField label="КПП" value={o.kpp??""}/><CardField label="ОГРН" value={o.ogrn??""}/>
              <CardField label="Юр. адрес" value={o.legalAddress??""}/>{o.actualAddress!==o.legalAddress&&<CardField label="Факт. адрес" value={o.actualAddress??""}/>}
              <CardField label="Сайт" value={o.website??""}/><CardField label="Территория" value={o.serviceRegion??""} copy={false}/>
              {o.domains.length>0&&<CardField label="Домены" value={o.domains.join(", ")}/>}
            </CardDisclosure>
            {(o.phones.length>1||o.emails.length>0)&&<CardDisclosure title="Общие контакты организации">{o.phones.map(phone=><CardField key={phone.id} label="Телефон" value={phone.phone}/>)}{o.emails.map(value=><CardField key={value} label="Email" value={value}/>)}</CardDisclosure>}
            {o.contacts.length>0&&<CardDisclosure title={`Сотрудники (${o.contacts.length})`}><div className="divide-y divide-[var(--border)]">{o.contacts.map(person=><div key={person.id} className="flex items-start gap-1 py-1.5"><div className="min-w-0 flex-1">{onOpenCrm?<button type="button" onClick={()=>onOpenCrm({tab:"contacts",id:person.id})} className="block max-w-full truncate text-left font-medium hover:underline">{person.name||person.email}</button>:<p className="break-words font-medium">{person.name||person.email}</p>}{person.position&&<p className="text-[11px] text-[var(--muted)]">{person.position}</p>}<p className="break-all text-[11px] text-[var(--muted)]">{person.email}</p></div><CopyButton value={person.email} label="Email"/></div>)}</div></CardDisclosure>}
            {o.branches.length>0&&<CardDisclosure title={`Филиалы (${o.branches.length})`}>{o.branches.map(branch=><div key={branch.id} className="border-b border-[var(--border)] py-1.5 last:border-0">{[branch.name,branch.city].filter(Boolean).join(" · ")}<CardField label="КПП" value={branch.kpp??""}/><CardField label="Адрес" value={branch.address??""}/></div>)}</CardDisclosure>}
            {o.contacts.length>0&&<CardDisclosure title="Управление связями">{o.contacts.map(person=><div key={person.id} className="flex items-center gap-2 py-1"><span className="min-w-0 flex-1 truncate">{person.name||person.email}</span><button type="button" className="shrink-0 rounded px-2 py-1 text-[var(--error)] hover:bg-[var(--hover)]" onClick={()=>void unlinkEmployee(person.id,o.id,person.name||person.email)}>Отвязать</button></div>)}</CardDisclosure>}
          </div>)}
          {address&&<section className="space-y-2 border-t border-[var(--border)] pt-2">
            <button type="button" onClick={()=>setTab("contact")} className="flex w-full items-center gap-2 text-left hover:text-[var(--accent)]">
              <UserRound size={15} className="shrink-0 text-[var(--muted)]"/>
              <span className="min-w-0 flex-1"><span className="block break-words font-medium">{displayName||address}</span>{displayName!==address&&<span className="block break-all text-[11px] text-[var(--muted)]">{address}</span>}{card?.contact?.position&&<span className="block text-[11px] text-[var(--muted)]">{card.contact.position}</span>}</span>
            </button>
            {card?.contact?.phones.slice(0,2).map(p=><div key={p.id} className="flex items-center gap-1">{p.phone}<CopyButton value={p.phone} label="телефон"/></div>)}
            <NotePreview key={address} title="Заметки о контакте" notes={[card?.contact?.notes??"",...(card?.contact?.noteItems??[]).map(n=>n.body)]} legacyKey={`contact-details:${address}`} onOpen={()=>setTab("notes")}/>
          </section>}
          {address&&cardLoading&&!card&&<p role="status" className="text-[var(--muted)]">Загрузка CRM-данных…</p>}
          {address&&card&&card.organizations.length===0&&<>
            {card.candidates.length>0&&<div className="rounded border border-[var(--border)] p-3"><div className="mb-1 font-medium">Возможные организации</div><p className="mb-2 text-[11px] text-[var(--muted)]">Связь не определена однозначно. Выберите организацию вручную — автоматическая привязка не выполняется.</p>{card.candidates.filter(c=>!card.quarantinedOrganizations?.some(q=>q.id===c.id)).map(c=><button type="button" key={c.id} className="block w-full border-t border-[var(--border)] py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>void linkOrganization(c.id)}><span className="font-medium">{c.name||`ИНН ${c.inn}`}</span> <span className="font-mono text-[10px] text-[var(--muted)]">{c.inn}</span></button>)}</div>}
            {hasDocuments&&documentState ? <div role="status" className="space-y-1 rounded border border-[var(--border)] p-2 text-[var(--muted)]">
              <p>{documentState==="working"?"Загрузка и анализ вложений…":documentState==="pending"?"Документы ожидают завершения анализа.":documentState==="disabled"?"Для этой папки не включена обработка документов.":documentState==="failed"?"Не удалось извлечь реквизиты из одного или нескольких документов.":documentState==="linked"?"Связь найдена. Обновление карточки…":documentState.startsWith("error: ")?"Ошибка загрузки или обработки: "+documentState.slice(7):"В документах не найден однозначный ИНН клиента."}</p>
              {documentState!=="working"&&documentState!=="linked"&&<button type="button" className="text-[var(--accent)] hover:underline" onClick={()=>setDocumentAttempt(v=>v+1)}>Проверить повторно</button>}
            </div>:<p className="text-[var(--muted)]">Организация пока не определена.</p>}
            <button type="button" className="w-full rounded border border-[var(--border)] px-3 py-2 text-left hover:bg-[var(--hover)]" onClick={()=>void createOrganization()}>Создать организацию по ИНН</button>
            {!hasDocuments&&<button type="button" className="w-full rounded border border-[var(--border)] px-3 py-2 text-[var(--accent)] hover:bg-[var(--hover)]" onClick={()=>onRequestCard(address)}>Запросить карточку организации</button>}
            <div className="space-y-1 rounded border border-[var(--border)] p-3">
              <label className="block">Привязать существующую организацию<input aria-label="Поиск организации по названию или ИНН" className="mt-1 w-full rounded border border-[var(--border)] bg-[var(--input)] p-1.5" value={linkQuery} onChange={e=>setLinkQuery(e.target.value)} onKeyDown={e=>{if(e.key==="Enter"){e.preventDefault();void searchOrganizations();}}} placeholder="Название или ИНН"/></label>
              <button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>void searchOrganizations()} disabled={!linkQuery.trim()}>Найти</button>
              {linkResults.map(o=><button type="button" key={o.id} className="block w-full border-t border-[var(--border)] py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>void linkOrganization(o.id)}><span className="font-medium">{o.name||`ИНН ${o.inn}`}</span><span className="ml-1 font-mono text-[10px] text-[var(--muted)]">{o.inn}</span></button>)}
            </div>
          </>}
          {address&&card&&card.reviewItems.length>0&&<div className="space-y-2 rounded border border-[var(--border)] p-3">
            <h4 className="text-[11px] font-medium text-[var(--text-secondary)]">Требует проверки</h4>
            {card.reviewItems.map(item=><div key={item.id} className="space-y-1 rounded bg-[var(--selected)] p-2">
              <div className="font-medium">{reviewLabels[item.kind]??"Уточнить данные CRM"}</div>
              <div className="text-[11px] text-[var(--muted)]">{[item.email,item.inn&&`ИНН ${item.inn}`,item.kpp&&`КПП ${item.kpp}`].filter(Boolean).join(" · ")}</div>
              {!item.organizationId&&card.candidates.length>0&&<select aria-label="Организация для проверки" className="w-full rounded border border-[var(--border)] bg-[var(--input)] p-1" value={reviewChoice[item.id]??""} onChange={e=>setReviewChoice(v=>({...v,[item.id]:e.target.value}))}><option value="">Выберите организацию…</option>{card.candidates.map(c=><option key={c.id} value={c.id}>{c.name||`ИНН ${c.inn}`}</option>)}</select>}
              <div className="flex gap-1"><button type="button" className="rounded border border-[var(--border)] px-2 py-1" onClick={()=>void resolveReview(item,"confirm")}>Подтвердить</button><button type="button" className="rounded border border-[var(--border)] px-2 py-1" onClick={()=>void resolveReview(item,"reject")}><span className="inline-flex items-center gap-1"><Ban size={11}/>Отклонить</span></button></div>
            </div>)}
          </div>}
        </div>}

        {tab==="files"&&<ClientDocuments key={scope} files={files} scope={effectiveDocumentScope} organization={documentOrg?.shortName||documentOrg?.name||undefined} canChooseOrganization={!!documentOrg} onScope={setDocumentScope} onSelect={onSelect} onExportRemote={onExportRemote} loading={filesLoading||pages.loading} error={filesError||pages.error||""} hasMore={pages.hasMore} onMore={()=>void pages.loadMore()} onRefresh={()=>setDocumentRevision(v=>v+1)}/>}

        {tab==="notes"&&<div className="space-y-3 p-3 text-xs"><h3 className="text-sm font-semibold">Заметки клиента</h3><p className="text-[var(--muted)]">Условия работы — в организации, личные особенности — в контакте.</p>{!card?.organizations.length&&!card?.contact&&<p className="text-[var(--muted)]">Сначала создайте контакт или привяжите организацию.</p>}
          {card?.organizations.map(o=><section key={o.id} className="space-y-2"><h4 className="border-t border-[var(--border)] pt-2 font-medium">Организация · {o.shortName||o.name||`ИНН ${o.inn}`}</h4><PanelNotes key={o.id} entityType="organization" entityId={o.id} notes={o.noteItems} onChanged={reloadCard}/></section>)}
          {card?.contact&&<section className="space-y-2"><h4 className="border-t border-[var(--border)] pt-2 font-medium">Контакт · {card.contact.name||card.contact.email}</h4><PanelNotes key={card.contact.id} entityType="contact" entityId={card.contact.id} notes={card.contact.noteItems} onChanged={reloadCard}/></section>}
          {address&&<details className="rounded border border-[var(--border)]"><summary className="cursor-pointer px-3 py-2 text-[var(--muted)]">Особые пометки и дополнительные данные</summary><ContactDetailsEditor key={`details:${address}`} address={address}/></details>}
          {card?.organizations.map(o=><details key={o.id} className="rounded border border-[var(--border)] p-2"><summary className="cursor-pointer text-[var(--muted)]">Ранее сохранённые заметки: {o.shortName||o.name||o.inn}</summary><OrganizationNotes key={o.inn} inn={o.inn}/></details>)}
        </div>}
      </div>
    </>}
  </aside>;
}

type CurrentFact={reference:string;kind:string;number?:string|null;date:string;subject?:string|null;login:string|null;header:unknown;items:{name:string;article?:string|null;quantity?:string|null;unit?:string|null}[];document?:{attachmentId:number;filename:string}|null;linked:boolean;totalMinor?:number;currency?:string;requirements?:{kind?:string}[]};
type MailContext={current?:{requests:CurrentFact[];proposals:CurrentFact[];linksReady:boolean}|null;currentUnavailable?:boolean;verified:boolean};
function MailContextHints({orgId,emailId,onOpenMail}:{orgId:number;emailId:number;onOpenMail?:(login:string,header:unknown)=>void}){
  const [data,setData]=useState<MailContext|null>(null);
  const [error,setError]=useState(false);
  useEffect(()=>{
    let active=true;
    const timer=window.setTimeout(()=>{void invoke<MailContext>("customer_mail_context",{organizationId:orgId,currentLocalId:emailId}).then(value=>{if(active)setData(value);}).catch(()=>{if(active)setError(true);});},250);
    return()=>{active=false;window.clearTimeout(timer);};
  },[orgId,emailId]);
  if(error)return <p className="text-[var(--muted)]">Сведения по письму временно недоступны.</p>;
  if(!data?.verified)return null;
  if(data.currentUnavailable)return <p className="text-[var(--muted)]">Не удалось загрузить сведения по открытому письму.</p>;
  if(!data.current?.requests.length&&!data.current?.proposals.length)return null;
  return <CurrentCommercialContext current={data.current!} orgId={orgId} emailId={emailId} onOpenMail={onOpenMail}/>;
}

type DocumentKind={attachment_id:number;kind:string;status:string};
type ClientDocument={email:Email;file:AttachmentInfo;classification?:DocumentKind};
const documentKindLabels:Record<string,string>={request:"Заявка",invoice:"Счёт",commercial_offer:"КП",contract:"Договор",specification:"Спецификация"};
function documentGroup(row:ClientDocument){
  const k=row.classification;
  return k&&k.status!=="rejected"&&Object.prototype.hasOwnProperty.call(documentKindLabels,k.kind)?k.kind:"other";
}
function ClientDocuments({files,scope,organization,canChooseOrganization,onScope,onSelect,onExportRemote,loading,error,hasMore,onMore,onRefresh}:{files:ClientDocument[];scope:"contact"|"organization";organization?:string;canChooseOrganization:boolean;onScope:(value:"contact"|"organization")=>void;onSelect:(e:Email)=>void;onExportRemote?:(e:Email,section:string,preview?:boolean)=>Promise<boolean>;loading:boolean;error:string;hasMore:boolean;onMore:()=>void;onRefresh:()=>void}){
  const [query,setQuery]=useState("");
  const [category,setCategory]=useState("all");
  const [busy,setBusy]=useState("");
  const [previewError,setPreviewError]=useState("");
  const previewLock=useRef(false);
  const keyOf=(row:ClientDocument)=>JSON.stringify([row.email.account,row.email.remote,row.file.id,row.file.section,row.file.filename]);
  const normalized=query.trim().toLocaleLowerCase("ru");
  const filtered=files.filter(row=>(category==="all"||documentGroup(row)===category)&&(!normalized||[row.file.filename,row.email.subject,documentKindLabels[documentGroup(row)]??""].some(s=>s.toLocaleLowerCase("ru").includes(normalized))));
  const preview=async(row:ClientDocument)=>{
    if(previewLock.current)return;
    previewLock.current=true;setBusy(keyOf(row));setPreviewError("");
    try{
      const ok=row.file.id!=null?await invoke<boolean>("export_attachment",{id:row.file.id,preview:true}):row.file.section&&onExportRemote?await onExportRemote(row.email,row.file.section,true):false;
      if(!ok)throw new Error("Не удалось открыть оригинал. Откройте письмо и попробуйте снова.");
    }catch(error){setPreviewError(String(error));}finally{previewLock.current=false;setBusy("");}
  };
  return <section className="min-w-0 text-xs">
    <div className="sticky top-0 z-10 space-y-2 border-b border-[var(--border)] bg-[var(--list)] p-2.5">
      <div className="flex items-center justify-between gap-2"><h3 className="font-semibold">Документы клиента</h3><button type="button" disabled={loading} onClick={onRefresh} className="text-[var(--accent)] hover:underline disabled:opacity-50">Обновить</button></div>
      {canChooseOrganization&&<div className="flex gap-1">{(["contact","organization"] as const).map(value=><button type="button" key={value} aria-pressed={scope===value} onClick={()=>onScope(value)} className={`rounded px-2 py-1 ${scope===value?"bg-[var(--selected)] font-medium":"text-[var(--muted)] hover:bg-[var(--hover)]"}`}>{value==="contact"?"Контакт":"Организация"}</button>)}</div>}
      {scope==="organization"&&organization&&<p className="truncate text-[var(--muted)]" title={organization}>{organization}</p>}
      <input aria-label="Поиск документа" value={query} onChange={e=>setQuery(e.target.value)} placeholder="Название файла или тема письма" className="w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5"/>
      <div className="flex flex-wrap gap-1">{[["all","Все"],["request","Заявки"],["invoice","Счета"],["commercial_offer","КП"],["contract","Договоры"],["specification","Спецификации"],["other","Прочие / не определены"]].map(([value,label])=><button type="button" key={value} aria-pressed={category===value} onClick={()=>setCategory(value)} className={`rounded px-2 py-1 ${category===value?"bg-[var(--selected)] font-medium":"text-[var(--muted)] hover:bg-[var(--hover)]"}`}>{label}</button>)}</div>
      <p className="text-[10px] text-[var(--muted)]">Найдено: {filtered.length} · по загруженной истории{hasMore?" (можно загрузить ещё)":""}</p>
    </div>
    {previewError&&<p role="alert" className="p-2 text-[var(--error)]">{previewError}</p>}
    {filtered.map(row=>{
      const kind=documentGroup(row);
      const openable=row.file.id!=null||!!(row.file.section&&onExportRemote);
      const date=row.email.timestamp?new Date(row.email.timestamp).toLocaleDateString("ru-RU"):row.email.date;
      return <article key={keyOf(row)} className="flex min-w-0 gap-2 border-b border-[var(--border)] px-2.5 py-2 hover:bg-[var(--hover)]">
        <Paperclip size={15} className="mt-1 shrink-0 text-[var(--muted)]"/>
        <div className="min-w-0 flex-1"><button type="button" onClick={()=>void preview(row)} disabled={!openable||!!busy} title={row.file.filename} className="block max-w-full truncate text-left font-medium hover:underline disabled:opacity-60">{row.file.filename}</button><p className="mt-0.5 truncate text-[10px] text-[var(--muted)]">{kind==="other"?"Тип не определён":documentKindLabels[kind]+(row.classification?.status==="verified"?" · проверено":" · распознано")} · {date}</p><p className="truncate text-[10px] text-[var(--muted)]" title={row.email.subject}>{row.email.subject}</p><div className="mt-1 flex flex-wrap gap-2"><button type="button" disabled={!openable||!!busy} onClick={()=>void preview(row)} className="text-[var(--accent)] hover:underline disabled:opacity-50">{busy===keyOf(row)?"Открывается…":"Просмотр"}</button><button type="button" onClick={()=>onSelect(row.email)} className="text-[var(--accent)] hover:underline">Письмо →</button></div></div>
      </article>;
    })}
    {error&&<p role="alert" className="p-3 text-[var(--error)]">{error}</p>}
    {loading&&<p role="status" className="p-3 text-[var(--muted)]">Загрузка документов…</p>}
    {!loading&&!error&&!filtered.length&&<p className="p-3 text-[var(--muted)]">{files.length?"Нет документов по выбранным условиям.":"В загруженной переписке нет проиндексированных вложений."}</p>}
    {hasMore&&!loading&&<button type="button" className="w-full p-2 text-[var(--accent)] hover:bg-[var(--hover)]" onClick={onMore}>Загрузить ещё письма и вложения</button>}
  </section>;
}

function CurrentCommercialContext({current,orgId,emailId,onOpenMail}:{current:NonNullable<MailContext["current"]>;orgId:number;emailId:number;onOpenMail?:(login:string,header:unknown)=>void}){
  const [payments,setPayments]=useState<Record<string,InvoicePayment>>({});
  const [busy,setBusy]=useState("");
  const [error,setError]=useState("");
  const running=useRef(false);
  const checkPayment=async(reference:string)=>{if(running.current)return;running.current=true;setBusy(reference);setError("");try{const payment=await invoke<InvoicePayment>("customer_context_payment",{organizationId:orgId,currentLocalId:emailId,reference});if(!payment?.state)throw new Error("Сведения об оплате недоступны");setPayments(old=>({...old,[reference]:payment}));}catch(e){setError(String(e));}finally{running.current=false;setBusy("");}};
  const preview=async(id:number)=>{try{if(!await invoke<boolean>("export_attachment",{id,preview:true}))throw new Error("Не удалось открыть оригинал");}catch(e){setError(String(e));}};
  if(!current.requests.length&&!current.proposals.length)return null;
  return <section className="space-y-2 border-b border-[var(--border)] pb-2"><h4 className="font-semibold">По открытому письму</h4>
    {[...current.requests,...current.proposals].map(row=><article key={row.reference} className="rounded border border-[var(--border)] p-2 space-y-1"><div className="font-medium">{row.kind==="request"?"Заявка":row.kind==="payment_invoice"?"Счёт":"Коммерческое предложение"}{row.number?" №"+row.number:""}</div><p className="text-[var(--muted)]">{row.date}{row.linked?" · связанная переписка":""}</p>{typeof row.totalMinor==="number"&&<p>{(row.totalMinor/100).toLocaleString("ru-RU",{minimumFractionDigits:2,maximumFractionDigits:2})} {row.currency}</p>}{row.items.map((item,i)=><p key={i} className="break-words">{[item.name,item.article,item.quantity,item.unit].filter(Boolean).join(" · ")}</p>)}{row.kind==="request"&&!!row.requirements?.length&&<p className="text-[var(--muted)]">В запросе распознаны дополнительные требования. См. оригинал.</p>}<div className="flex flex-wrap gap-2">{row.login&&onOpenMail&&<button type="button" className="text-[var(--accent)] hover:underline" onClick={()=>onOpenMail(row.login!,row.header)}>Письмо</button>}{row.document&&<button type="button" className="text-[var(--accent)] hover:underline" title={row.document.filename} onClick={()=>void preview(row.document!.attachmentId)}>Оригинал</button>}{row.kind==="payment_invoice"&&<button type="button" disabled={!!busy} className="text-[var(--accent)] hover:underline disabled:opacity-50" onClick={()=>void checkPayment(row.reference)}>{busy===row.reference?"Проверка…":payments[row.reference]?"Обновить оплату":"Проверить оплату"}</button>}</div>{payments[row.reference]&&<InvoicePaymentPanel payment={payments[row.reference]}/>}</article>)}
    {!current.linksReady&&<p className="text-[var(--muted)]">Связи заявок и предложений ещё не обновлены. Показаны прямые источники.</p>}{error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
  </section>;
}

function OrganizationNotes({inn}:{inn:string}){
 const [notes,setNotes]=useState("");
 const [ready,setReady]=useState(false);
 const [status,setStatus]=useState("");
 const key="organization-notes:"+inn;
 useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key}).then(v=>{if(active){setNotes(v??"");setReady(true);}}).catch(e=>{if(active)setStatus(String(e));});return()=>{active=false;};},[key]);
 return <div className="mt-3 space-y-2"><h4 className="text-[11px] font-medium text-[var(--text-secondary)]">Мои заметки об организации</h4><textarea disabled={!ready} rows={5} value={notes} onChange={e=>{setNotes(e.target.value);setStatus("");}} className="w-full rounded border border-[var(--border)] bg-[var(--input)] p-2"/><button type="button" disabled={!ready} onClick={async()=>{try{await invoke("save_setting",{key,payload:notes});setStatus("Сохранено");}catch(e){setStatus(String(e));}}} className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)] disabled:opacity-40">Сохранить заметки</button><span role="status" className="ml-2 text-[var(--muted)]">{status}</span></div>;
}

export default memo(ContactPanelImpl);
