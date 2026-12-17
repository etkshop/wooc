"use client";
import type { Label } from "./workspaceTypes";
import {
  MailOpen,
  Mail,
  Paperclip,
  Download,
  Eye,
  Reply,
  ReplyAll,
  Forward,
  FolderInput,
  Star,
  ShieldAlert,
  ShieldCheck,
  X,
  Tag,
  MoreHorizontal,
  UserRound,
  ChevronDown,
  ChevronUp,
  FileText,
  FileImage,
  FileArchive,
  FileSpreadsheet,
  File,
  LoaderCircle,
} from "lucide-react";

import { invoke } from "@tauri-apps/api/core";
import { useState, useEffect, useSyncExternalStore, useRef } from "react";
import type { Email } from "./EmailList";
import type { Folder, RemoteFolder } from "./Sidebar";
import { folderDisplayName } from "./folderNames";

interface EmailViewProps {
  onContact?:()=>void;
  compact?:boolean;
  mode?:"mail"|"dialog";
  onMode?:(mode:"mail"|"dialog")=>void;
  allEmails?:Email[];
  resolvedThread?:Email[];
  onLoad?:(email:Email)=>void;
  email: Email | null;
  onClose: () => void;
  isSpam: boolean;
  folders: RemoteFolder[];
  onExportRemote: (email: Email, section: string, preview?: boolean) => Promise<boolean>;
  onStar: (id: number) => void;
  onUnread: (id: number) => void;
  onMove: (id: number, folder: Folder) => void;
  onReply: (email: Email, mode: "reply" | "all" | "forward") => void;
  labels?: Label[];
  mailLabels?: Label[];
  onToggleLabel?: (mailId: number, labelId: number, add: boolean) => void;
  onOpenRules?: () => void;
}

function subscribeTheme(callback:()=>void){
  const observer=new MutationObserver(callback);
  observer.observe(document.documentElement,{attributes:true,attributeFilter:["data-theme"]});
  return ()=>observer.disconnect();
}
const getTheme=()=>document.documentElement.dataset.theme==="light";
const serverTheme=()=>false;

const iconButton =
  "rounded-lg p-2 text-[var(--muted)] transition-colors hover:bg-[var(--hover)] hover:text-[var(--text)]";

export default function EmailView({
  email,onContact,
  compact=false,mode="mail",onMode,allEmails=[],resolvedThread,onLoad,
  onClose,
  isSpam,
  folders,
  onExportRemote,
  onStar,
  onUnread,
  onMove,
  onReply,
  labels = [],
  mailLabels = [],
  onToggleLabel,
  onOpenRules,
}: EmailViewProps) {
  const light=useSyncExternalStore(subscribeTheme,getTheme,serverTheme);
  const [documentsOnly,setDocumentsOnly]=useState(false);
  useEffect(()=>setDocumentsOnly(false),[email?.id]);
  const [labelsOpen,setLabelsOpen]=useState(false);
  useEffect(()=>setLabelsOpen(false),[email?.id]);
  const [exporting,setExporting]=useState<string|null>(null);
  const [exportError,setExportError]=useState("");
  const [exportErrorKey,setExportErrorKey]=useState("");
  const [localPreview,setLocalPreview]=useState<{url:string;name:string;mime:string;emailId:number;attachmentId:number}|null>(null);
  useEffect(()=>()=>{if(localPreview)URL.revokeObjectURL(localPreview.url);},[localPreview]);
  useEffect(()=>setLocalPreview(null),[email?.id]);
  const exportFile=async(file: NonNullable<Email["attachments"]>[number], preview=false)=>{
    const key=String(file.id ?? file.section);
    setExporting(key);setExportError("");setExportErrorKey("");
    try { if(preview && email && file.id!==null && file.size<=16777216 && ["application/pdf","image/png","image/jpeg","image/gif","image/webp"].includes(file.mime_type.toLowerCase())) {
      const bytes=await invoke<number[]>("preview_attachment_bytes",{id:file.id});
      const mime=file.mime_type.toLowerCase();
      setLocalPreview({url:URL.createObjectURL(new Blob([new Uint8Array(bytes)],{type:mime})),name:file.filename,mime,emailId:email.id,attachmentId:file.id});
    } else if(file.id!==null) await invoke<boolean>("export_attachment",{id:file.id,preview}); else if(email && file.section) await onExportRemote(email,file.section,preview); }
    catch { setExportErrorKey(key); setExportError(preview ? "Не удалось открыть предварительный просмотр." : "Не удалось сохранить или загрузить файл. Проверьте права доступа и повторите попытку."); }
    finally { setExporting(null); }
  };
  const [moveOpen,setMoveOpen]=useState(false);
  useEffect(()=>setMoveOpen(false),[email?.id]);
  const [moreOpen,setMoreOpen]=useState(false);
  useEffect(()=>setMoreOpen(false),[email?.id]);
  const [detailsOpen,setDetailsOpen]=useState(false);
  useEffect(()=>setDetailsOpen(false),[email?.id]);
  useEffect(()=>{if(!moveOpen&&!labelsOpen&&!moreOpen)return;const close=(e:MouseEvent)=>{const target=e.target as HTMLElement|null;if(target?.closest("[data-mail-menu]"))return;setMoveOpen(false);setLabelsOpen(false);setMoreOpen(false);};const key=(e:KeyboardEvent)=>{if(e.key==="Escape"){e.preventDefault();e.stopPropagation();setMoveOpen(false);setLabelsOpen(false);setMoreOpen(false);}};window.addEventListener("mousedown",close);window.addEventListener("keydown",key,true);return()=>{window.removeEventListener("mousedown",close);window.removeEventListener("keydown",key,true);};},[moveOpen,labelsOpen,moreOpen]);
  const [textMode, setTextMode] = useState(compact);
  const htmlFrame=useRef<HTMLIFrameElement>(null);
  const [htmlHeight,setHtmlHeight]=useState(120);
  useEffect(()=>{
    const frame=htmlFrame.current;
    if(!frame)return;
    let observer:ResizeObserver|undefined;
    const measure=()=>{const doc=frame.contentDocument;if(!doc?.body)return;const body=doc.body;const height=Math.max(80,Math.ceil(body.getBoundingClientRect().height),body.scrollHeight);setHtmlHeight(old=>old===height?old:height);};
    const load=()=>{observer?.disconnect();const body=frame.contentDocument?.body;if(body){observer=new ResizeObserver(measure);observer.observe(body);observer.observe(frame);measure();}};
    frame.addEventListener("load",load);load();
    return()=>{frame.removeEventListener("load",load);observer?.disconnect();};
  },[email?.id,email?.html,textMode,compact,mode]);
  useEffect(() => { setTextMode(compact); }, [email?.id,compact]);
  const [showQuote,setShowQuote]=useState(false);
  const [showSignature,setShowSignature]=useState(false);
  useEffect(()=>setShowSignature(false),[email?.id]);
  useEffect(()=>setShowQuote(false),[email?.id]);
  const [expanded,setExpanded]=useState<Set<number>>(new Set());
  useEffect(()=>setExpanded(new Set(email?[email.id]:[])),[email?.id,mode]);
  useEffect(()=>{
    if(mode!=="dialog"||!email)return;
    const frame=requestAnimationFrame(()=>document.getElementById(`thread-message-${email.id}`)?.scrollIntoView({block:"nearest"}));
    return ()=>cancelAnimationFrame(frame);
  },[email?.id,mode]);
  if(email && localPreview?.emailId===email.id){
    return <section className="flex h-full min-h-0 flex-col bg-[var(--background)] text-[var(--text)]">
      <header className="flex shrink-0 items-center gap-2 border-b border-[var(--border)] p-2"><button onClick={()=>setLocalPreview(null)} className={iconButton} title="Назад" aria-label="Назад"><X size={18}/></button><span className="min-w-0 flex-1 truncate text-sm font-medium" title={localPreview.name}>{localPreview.name}</span><button className={iconButton} title="Открыть системным просмотрщиком" onClick={()=>{void invoke("export_attachment",{id:localPreview.attachmentId,preview:true}).catch(()=>setExportError("Не удалось открыть файл"));}}><Eye size={16}/></button></header>
      {exportError&&<p role="alert" className="p-2 text-xs text-[var(--error)]">{exportError}</p>}
      <div className="min-h-0 flex-1 overflow-auto">{localPreview.mime==="application/pdf"?<iframe title={localPreview.name} src={localPreview.url} className="h-full w-full border-0" sandbox=""/>:<img src={localPreview.url} alt={localPreview.name} className="mx-auto max-w-full object-contain"/>}</div>
    </section>;
  }
  if(email && documentsOnly && email.attachments?.length){
    return <section className="flex h-full min-h-0 flex-col bg-[var(--background)] text-[var(--text)]">
      <header className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--border)] p-3"><button onClick={()=>setDocumentsOnly(false)} className="rounded border border-[var(--border)] px-3 py-2 text-xs hover:bg-[var(--hover)]">← К письму</button><span className="text-sm font-semibold">Документы ({email.attachments.length})</span></header>
      <div className="min-h-0 flex-1 overflow-y-auto p-4"><p className="mb-4 break-words text-sm text-[var(--muted)]">{email.subject}</p>
      {exportError&&<p role="alert" className="mb-3 text-sm text-[var(--error)]">{exportError}</p>}
      <div className="divide-y divide-[var(--border)] rounded-md border border-[var(--border)]">{email.attachments.map((file,index)=>{const {Icon,cls}=attachmentGlyph(file);const key=String(file.id ?? file.section);const busy=exporting===key;return <article key={file.id??file.section??index} className="flex min-w-0 items-center gap-2 px-2 py-1.5 hover:bg-[var(--hover)]"><span className="flex h-8 w-8 shrink-0 items-center justify-center rounded bg-[var(--surface)]"><Icon size={17} className={cls}/></span><div className="min-w-0 flex-1"><h3 title={file.filename} className="truncate text-sm font-medium">{file.filename}</h3><p className="truncate text-[11px] text-[var(--muted)]">{formatSize(file.size)} · {busy?"Загрузка…":exportErrorKey===key?"Ошибка загрузки":file.stored?"Локальный файл":"На сервере"}</p></div><button title="Открыть" aria-label={"Открыть "+file.filename} disabled={exporting!==null||(file.id===null&&!file.section)} onClick={()=>void exportFile(file,true)} className="shrink-0 rounded p-1.5 hover:bg-[var(--selected)] disabled:opacity-50">{busy?<LoaderCircle size={16} className="animate-spin"/>:<Eye size={16}/>}</button><button title="Сохранить" aria-label={"Сохранить "+file.filename} disabled={exporting!==null||(file.id===null&&!file.section)} onClick={()=>void exportFile(file)} className="shrink-0 rounded p-1.5 hover:bg-[var(--selected)] disabled:opacity-50"><Download size={16}/></button></article>;})}</div></div>
    </section>;
  }
  if(email && mode==="dialog"){
    const ids=(e:Email)=>[e.messageId,e.inReplyTo,e.references].flatMap(value=>{
      const raw=(value??"").trim();
      const bracketed=Array.from(raw.matchAll(/<([^<>\s]+)>/g),m=>m[1]);
      return bracketed.length?bracketed:raw.split(/\s+/).filter(v=>/^[^<>\s@]+@[^<>\s@]+$/.test(v));
    });
    const candidates=(resolvedThread??allEmails).filter(e=>e.account===email.account&&e.id!==email.id);
    candidates.push(email);
    const byKey=new Map<string,Email[]>();
    for(const e of candidates)for(const key of new Set(ids(e))){
      const bucket=byKey.get(key)??[];bucket.push(e);byKey.set(key,bucket);
    }
    const members=new Map<number,Email>([[email.id,email]]);
    const queue=[email], visited=new Set<string>();
    for(let i=0;i<queue.length;i++)for(const key of ids(queue[i])){
      if(visited.has(key))continue;
      visited.add(key);
      for(const e of byKey.get(key)??[])if(!members.has(e.id)){members.set(e.id,e);queue.push(e);}
    }
    const unique=new Map<string,Email>();
    for(const e of members.values()){
      const key=e.messageId?.trim().replace(/^<|>$/g,"")||`local:${e.id}`;
      if(!unique.has(key)||e.id===email.id)unique.set(key,e);
    }
    const thread=[...unique.values()].sort((a,b)=>(a.timestamp??0)-(b.timestamp??0)||a.id-b.id);
    const toggle=(e:Email)=>{const next=new Set(expanded);if(next.has(e.id))next.delete(e.id);else{next.add(e.id);onLoad?.(e);}setExpanded(next);};
    return <section className="flex h-full min-w-0 flex-col bg-[var(--background)]">
      <header className="flex flex-wrap items-center gap-1 border-b border-[var(--border)] px-3 py-2 text-xs"><button className={iconButton} onClick={()=>onMode?.("mail")}>Письмо</button><button className="rounded bg-[var(--selected)] px-3 py-2 text-[var(--text)]">Диалог</button><span className="text-[var(--muted)]">{thread.length} {thread.length%100>=11&&thread.length%100<=14?"писем":thread.length%10===1?"письмо":thread.length%10>=2&&thread.length%10<=4?"письма":"писем"}</span><button className={iconButton} title="Предыдущее письмо" onClick={()=>{const e=thread[Math.max(0,thread.findIndex(e=>expanded.has(e.id))-1)];setExpanded(new Set([e.id]));onLoad?.(e);document.getElementById(`thread-message-${e.id}`)?.scrollIntoView({block:"start"});}}>↑</button><button className={iconButton} title="Следующее письмо" onClick={()=>{const e=thread[Math.min(thread.length-1,thread.findIndex(e=>expanded.has(e.id))+1)];setExpanded(new Set([e.id]));onLoad?.(e);document.getElementById(`thread-message-${e.id}`)?.scrollIntoView({block:"start"});}}>↓</button><button className={iconButton} onClick={()=>{setExpanded(new Set(thread.map(e=>e.id)));thread.forEach(e=>{if(!expanded.has(e.id))onLoad?.(e);});}}>Раскрыть все</button><button className={iconButton} onClick={()=>setExpanded(new Set())}>Свернуть все</button><button className={iconButton+" ml-auto"} onClick={onClose}><X size={18}/></button></header>
      <h1 className="shrink-0 border-b border-[var(--border)] px-4 py-3 text-base font-semibold text-[var(--text)]" title={email.subject}>{email.subject}</h1>
      <div className="min-h-0 flex-1 overflow-y-auto p-3">{thread.map(e=>{
        const outgoing=folders.some(f=>f.account===e.account&&f.name===e.remote?.folder&&f.attributes.some(a=>/sent/i.test(a)))||e.address.trim().toLowerCase()===e.account?.trim().toLowerCase();
        const count=e.attachments?.length;
        return <article id={`thread-message-${e.id}`} key={e.id} className={`mb-3 min-w-0 rounded-xl border ${outgoing?"ml-[clamp(12px,6%,56px)] rounded-tr-sm border-r-[3px] border-r-[var(--dialog-selected)] bg-[var(--dialog-outgoing)]":"mr-[clamp(12px,6%,56px)] rounded-tl-sm border-l-[3px] border-l-[var(--dialog-selected)] bg-[var(--dialog-incoming)]"} ${e.id===email.id?"border-[var(--dialog-selected)] ring-1 ring-[var(--dialog-selected)]/40":"border-y-[var(--border)] "+(outgoing?"border-l-[var(--border)]":"border-r-[var(--border)]")}`}>
          <button className="flex w-full flex-col gap-1 px-3 py-2 text-left" onClick={()=>toggle(e)} aria-expanded={expanded.has(e.id)}>
            <span className="flex w-full items-center justify-between gap-2 text-sm text-[var(--text)]"><span className="flex min-w-0 items-center gap-2"><span className={`shrink-0 text-xs ${outgoing?"text-[var(--muted)]":"text-[var(--text)]"}`}>{outgoing?"↗ Исходящее":"↙ Входящее"}</span><span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[10px] font-semibold text-white" style={{backgroundColor:e.color}}>{e.avatar}</span><span className="truncate font-medium">{e.sender}</span></span><span className="shrink-0 text-xs text-[var(--muted)]">{e.date}</span></span>
            <span className="flex w-full items-center gap-2 text-xs text-[var(--muted)]"><span>{folderDisplayName(e.remote?.folder??e.folder).split(/[/.]/).filter(Boolean).pop()}</span>{(count?count>0:e.attachment)&&<span className="flex items-center gap-1" title="Вложения"><Paperclip size={13}/>{count||""}</span>}<span className="ml-auto">{expanded.has(e.id)?"Свернуть":"Раскрыть"}</span></span>
            {!expanded.has(e.id)&&<span className="line-clamp-2 text-xs leading-5 text-[var(--text)]">{e.preview||"Нет текстового превью"}</span>}
          </button>
          {expanded.has(e.id)&&<div className="border-t border-[var(--border)]"><EmailView compact email={e} onClose={()=>toggle(e)} isSpam={folders.some(f=>f.account===e.account&&f.name===e.remote?.folder&&f.attributes.some(a=>/junk/i.test(a)))} folders={folders} onExportRemote={onExportRemote} onStar={onStar} onUnread={onUnread} onMove={onMove} onReply={onReply} labels={labels} mailLabels={e.id===email.id?mailLabels:[]} onToggleLabel={onToggleLabel} onOpenRules={onOpenRules}/></div>}</article>;})}</div>
    </section>;
  }
  if (!email) {
    return (
      <section className="flex h-full items-center justify-center bg-[var(--background)]">
        <div className="flex flex-col items-center gap-4 text-center">
          <div className="flex h-20 w-20 items-center justify-center rounded-2xl border border-[var(--border)] bg-[var(--list)]">
            <MailOpen
              size={34}
              strokeWidth={1.2}
              className="text-[var(--muted)]"
            />
          </div>

          <p className="text-sm text-[var(--muted)]">
            Выберите письмо для чтения
          </p>

          <span className="text-xs text-[var(--muted)]">
            Используйте J и K для навигации
          </span>
        </div>
      </section>
    );
  }

  function attachmentGlyph(file:NonNullable<Email["attachments"]>[number]){
    const mime=file.mime_type.toLowerCase();
    const name=file.filename.toLowerCase();
    if(mime.startsWith("image/"))return {Icon:FileImage,cls:"text-[var(--accent)]"};
    if(mime==="application/pdf"||name.endsWith(".pdf")||name.endsWith(".doc")||name.endsWith(".docx")||name.endsWith(".txt")||name.endsWith(".rtf"))return {Icon:FileText,cls:"text-[var(--error)]"};
    if(name.endsWith(".xls")||name.endsWith(".xlsx")||name.endsWith(".csv")||mime.includes("spreadsheet"))return {Icon:FileSpreadsheet,cls:"text-[var(--success)]"};
    if(name.endsWith(".zip")||name.endsWith(".rar")||name.endsWith(".7z")||name.endsWith(".gz"))return {Icon:FileArchive,cls:"text-[var(--warning)]"};
    return {Icon:File,cls:"text-[var(--muted)]"};
  }
  function formatSize(size:number){return size<1024?size+" Б":size<1048576?(size/1024).toFixed(1)+" КБ":(size/1048576).toFixed(1)+" МБ";}

  return (
    <section className={`flex ${compact?"":"h-full"} min-w-0 flex-col bg-[var(--background)]`}>
      {/* Панель действий */}
      <header className={`flex ${compact?"min-h-10":"min-h-11"} shrink-0 flex-wrap items-center gap-0.5 border-b border-[var(--border)] px-2 py-1`}>
        {onMode&&<div role="group" aria-label="Режим просмотра" className="mr-1 flex shrink-0 items-center rounded-md border border-[var(--border)] p-0.5 text-xs">
          <button type="button" aria-pressed={true} className="rounded bg-[var(--selected)] px-2 py-1 text-[var(--text)]" onClick={()=>onMode("mail")}>Письмо</button>
          <button type="button" aria-pressed={false} className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>onMode("dialog")}>Диалог</button>
        </div>}
        <button title="Ответить (R)" aria-label="Ответить" className={iconButton} onClick={() => onReply(email, "reply")}><Reply size={17}/></button>
        <button title="Ответить всем (A)" aria-label="Ответить всем" className={iconButton} onClick={() => onReply(email, "all")}><ReplyAll size={17}/></button>
        <button title="Переслать (F)" aria-label="Переслать" className={iconButton} onClick={() => onReply(email, "forward")}><Forward size={17}/></button>
        <div className="mx-1 h-5 w-px bg-[var(--border)]" />
        <div className="relative" data-mail-menu>
          <button title="Переместить в папку" aria-label="Переместить в папку" aria-expanded={moveOpen} disabled={!email.remote} className={iconButton+" disabled:opacity-40"} onClick={()=>{setMoveOpen(v=>!v);setLabelsOpen(false);setMoreOpen(false);}}><FolderInput size={17}/></button>
          {moveOpen && <div role="menu" className="absolute left-0 top-full z-30 mt-1 max-h-80 w-64 overflow-auto rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--list)] p-1 shadow-[var(--elevation)]">
            <div className="px-2 py-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">Переместить в папку</div>
            {folders.filter(f=>f.account===email.account && f.name!==email.remote?.folder && !f.attributes.some(a=>/trash|archive|noselect/i.test(a)) && !/(^|[/.])(trash|deleted|deleted items|archive|archives|корзина|удаленные|удалённые|архив)$/i.test(folderDisplayName(f.name,f.attributes,f.delimiter))).map(f=><button role="menuitem" key={f.name} className="block w-full truncate rounded px-2 py-1.5 text-left text-xs text-[var(--text)] hover:bg-[var(--hover)]" onClick={()=>{setMoveOpen(false);onMove(email.id,`mailbox:${JSON.stringify([f.account,f.name])}`);}}>{folderDisplayName(f.name,f.attributes,f.delimiter)}</button>)}
            <button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left text-xs text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>setMoveOpen(false)}>Отмена</button>
          </div>}
        </div>
        {onToggleLabel&&<div className="relative" data-mail-menu>
          <button title="Метки письма" aria-label="Метки письма" aria-expanded={labelsOpen} className={iconButton} onClick={()=>{setLabelsOpen(v=>!v);setMoveOpen(false);setMoreOpen(false);}}><Tag size={17}/></button>
          {labelsOpen&&<div role="menu" className="absolute left-0 top-full z-30 mt-1 max-h-72 w-56 overflow-auto rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--list)] p-1 shadow-[var(--elevation)]">
            {labels.length===0&&<p className="px-2 py-2 text-xs text-[var(--muted)]">Меток пока нет. Создайте их в настройках.</p>}
            {labels.map(l=>{const assigned=mailLabels.some(x=>x.id===l.id);return <button key={l.id} type="button" role="menuitemcheckbox" aria-checked={assigned} className="flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-xs hover:bg-[var(--hover)]" onClick={()=>onToggleLabel(email.id,l.id,!assigned)}><span className="h-2.5 w-2.5 rounded-full" style={{background:l.color}}/><span className="min-w-0 flex-1 truncate">{l.name}</span>{assigned&&<span className="text-[var(--accent)]">✓</span>}</button>;})}
          </div>}
        </div>}
        <button title="Важное (S)" aria-label={email.starred?"Убрать из важных":"Отметить важным"} aria-pressed={email.starred} className={`${iconButton} ${email.starred ? "!text-[var(--warning)]" : ""}`} onClick={() => onStar(email.id)}><Star size={17} fill={email.starred ? "currentColor" : "none"} /></button>
        <div className="relative" data-mail-menu>
          <button title="Ещё действия" aria-label="Ещё действия" aria-expanded={moreOpen} className={iconButton} onClick={()=>{setMoreOpen(v=>!v);setMoveOpen(false);setLabelsOpen(false);}}><MoreHorizontal size={18}/></button>
          {moreOpen&&<div role="menu" className="absolute left-0 top-full z-30 mt-1 w-56 rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--list)] p-1 text-xs shadow-[var(--elevation)]">
            <button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);onUnread(email.id);}}>Отметить непрочитанным</button>
            <button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);onMove(email.id,isSpam?"inbox":"spam");}}>{isSpam?"Не спам — вернуть во входящие":"Отметить как спам"}</button>
            {!!email.attachments?.length&&<><div className="my-1 border-t border-[var(--border)]"/><button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);setDocumentsOnly(true);}}>Документы ({email.attachments.length})</button></>}
            {onOpenRules&&<><div className="my-1 border-t border-[var(--border)]"/><button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);onOpenRules();}}>Правила сортировки…</button></>}
          </div>}
        </div>
        <div className="flex-1" />
        {onContact&&<button title="Карточка клиента" aria-label="Карточка клиента" className={iconButton} onClick={onContact}><UserRound size={17}/></button>}
        <button title="Закрыть письмо" aria-label="Закрыть письмо" onClick={onClose} className={iconButton}><X size={17}/></button>
      </header>

      {/* Содержимое */}
      <div className={compact?"min-w-0":"min-h-0 flex-1 overflow-y-auto overflow-x-hidden"}>
        <article className={compact?"min-w-0 px-4 py-2":"mx-auto max-w-[800px] px-6 py-5"}>
          {!compact && <>
          <h1 className="mb-1.5 [overflow-wrap:anywhere] text-base font-semibold leading-relaxed tracking-tight text-[var(--text)]">
            {email.subject}
          </h1>
          {mailLabels.length>0&&<div className="mb-2 flex flex-wrap gap-1">{mailLabels.map(l=><span key={l.id} className="rounded-full px-2 py-0.5 text-[11px] font-medium text-white" style={{background:l.color}}>{l.name}</span>)}</div>}

          <div className="border-b border-[var(--border)] pb-3">
            <button type="button" aria-expanded={detailsOpen} onClick={()=>setDetailsOpen(v=>!v)} className="flex w-full items-center gap-2.5 rounded text-left hover:bg-[var(--hover)]">
              <span title="Карточка клиента" className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white" style={{ backgroundColor: email.color }}>{email.avatar}</span>
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium text-[var(--text)]">{email.sender}</span>
                <span className="block truncate text-xs text-[var(--muted)]">{email.address}</span>
              </span>
              <span className="shrink-0 text-xs text-[var(--muted)]">{email.date}</span>
              {detailsOpen?<ChevronUp size={14} className="shrink-0 text-[var(--muted)]"/>:<ChevronDown size={14} className="shrink-0 text-[var(--muted)]"/>}
            </button>
            {detailsOpen&&<dl className="mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 rounded-[var(--radius-sm)] bg-[var(--list)] p-2 text-xs">
              <dt className="text-[var(--muted)]">От</dt><dd className="break-all text-[var(--text)]">{email.sender} &lt;{email.address}&gt;</dd>
              {email.to&&email.to.length>0&&<><dt className="text-[var(--muted)]">Кому</dt><dd className="break-all text-[var(--text)]">{email.to.join(", ")}</dd></>}
              {email.cc&&email.cc.length>0&&<><dt className="text-[var(--muted)]">Копия</dt><dd className="break-all text-[var(--text)]">{email.cc.join(", ")}</dd></>}
              <dt className="text-[var(--muted)]">Дата</dt><dd className="text-[var(--text)]">{email.date}</dd>
              <dt className="text-[var(--muted)]">Папка</dt><dd className="text-[var(--text)]">{folderDisplayName(email.remote?.folder??email.folder)}</dd>
            </dl>}
          </div>
          </>}
          <div className={`max-w-[720px] [overflow-wrap:anywhere] ${compact?"py-1 leading-6":"py-5 whitespace-pre-wrap"} text-[15px] leading-7 text-[var(--text)]`}>
            {email.html && <button className="mb-3 block text-xs text-[var(--accent)]" onClick={() => setTextMode(v => !v)}>{textMode ? "HTML" : "Текст"}</button>}
            {email.html && (!textMode || !email.body.trim()) ? <><div className={compact?"mb-2":"hidden"}><button className="text-xs text-[var(--accent)]" onClick={()=>setShowQuote(v=>!v)}>{showQuote?"Скрыть цитаты":"Показать цитаты"}</button><button className="ml-4 text-xs text-[var(--accent)]" onClick={()=>setShowSignature(v=>!v)}>{showSignature?"Скрыть подпись":"Показать подпись"}</button></div><iframe ref={htmlFrame} key={email.id} title="HTML письма" sandbox="allow-same-origin" referrerPolicy="no-referrer" scrolling="no" style={{height:htmlHeight}} className="block w-full rounded bg-[var(--background)]" srcDoc={'<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; script-src \'none\'; style-src \'unsafe-inline\'; img-src data:; form-action \'none\'; base-uri \'none\'">' + email.html + (compact&&!showQuote?`<style>blockquote[type="cite"],.gmail_quote,.yahoo_quoted,.moz-cite-prefix,blockquote[data-mce-style],.yandex_quote,.yandex-quote,.mailru-quote,.mailru_quote,.js-helper-quote,#divRplyFwdMsg,#divRplyFwdMsg ~ *,#appendonsend ~ *{display:none!important}</style>`:"") + (compact&&!showSignature?`<style>.moz-signature,.gmail_signature,[data-smartmail="gmail_signature"],#Signature,.yandex-signature,.mailru-signature{display:none!important}</style>`:"") + `<style>html,body{color-scheme:${light?"light":"dark"};background:${light?"#ffffff":"#111216"}!important;color:${light?"#282b39":"#d4d4d8"}!important;margin:0;padding:0;font:15px/1.85 system-ui,sans-serif;} body *:not(img):not(svg):not(path){background-color:transparent!important;color:inherit!important;} a,a *{color:${light?"#485bc9":"#93b4ff"}!important;} img{max-width:100%;height:auto;} table{max-width:100%!important;overflow-wrap:anywhere;} body{overflow-wrap:anywhere;display:flow-root;} html,body{overflow:visible!important;height:auto!important;max-height:none!important;} html{overflow:hidden!important;} body *:not(img):not(svg):not(path){overflow-y:visible!important;max-height:none!important;} td,th{max-width:100%;overflow-wrap:anywhere;} td,th{border-color:${light?"#dce0e8":"#52525b"}!important;} pre{white-space:pre-wrap;overflow-wrap:anywhere;}</style>`} /></> : (()=>{const body=email.body||"Текстовая версия отсутствует";if(!compact)return body;const blocks=email.segments?.map(segment=>({kind:segment.kind,lines:[segment.text]}))??[{kind:"body" as const,lines:[body]}];return <>{blocks.map((block,i)=>block.kind==="body"?<div className="whitespace-pre-wrap" key={i}>{block.lines.join("\n").trim()}</div>:<div key={i} className="my-1"><button className="text-xs text-[var(--accent)]" onClick={()=>block.kind==="quote"?setShowQuote(v=>!v):setShowSignature(v=>!v)}>{block.kind==="quote"?(showQuote?"Скрыть цитату":"Показать цитату"):(showSignature?"Скрыть подпись":"Показать подпись")}</button>{(block.kind==="quote"?showQuote:showSignature)&&<div className="mt-1 whitespace-pre-wrap border-l border-[var(--border)] pl-3 text-[var(--muted)]">{block.lines.join("\n")}</div>}</div>)}</>;})()}
          </div>

          {email.attachmentError && <p className="mb-4 text-sm text-[var(--warning)]">Не удалось обработать вложения. Откройте письмо повторно.</p>}
          {!!email.attachments?.length && <section className="mb-6 border-t border-[var(--border)] pt-4">
            <div className="mb-3 flex items-center justify-between gap-2"><h2 className="text-sm font-medium text-[var(--text)]">Вложения ({email.attachments.length})</h2><button aria-pressed={documentsOnly} onClick={()=>setDocumentsOnly(v=>!v)} className="rounded border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)]">{documentsOnly?"Вернуться к письму":"Документы"}</button></div>
            {exportError && <p role="alert" className="mb-2 text-xs text-[var(--error)]">{exportError}</p>}
            <div className="grid gap-2">
              {email.attachments.map(file => {
                const key=String(file.id ?? file.section);
                const busy=exporting===key;
                const {Icon,cls}=attachmentGlyph(file);
                return <div key={key} className="flex items-center gap-2 rounded-[var(--radius-md)] border border-[var(--border)] px-2 py-1.5 hover:bg-[var(--hover)]">
                <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--radius-sm)] bg-[var(--surface)]"><Icon size={17} className={cls}/></span>
                <div className="min-w-0 flex-1">
                  <p className="break-all text-sm text-[var(--text)]"><button className="text-left hover:underline disabled:opacity-50" disabled={exporting!==null || (file.id===null && !file.section)} onClick={()=>void exportFile(file,true)}>{file.filename}</button><span className={`ml-2 text-xs ${exportErrorKey===key?"text-[var(--error)]":"text-[var(--muted)]"}`}>{busy?"Загрузка…":exportErrorKey===key?"Ошибка загрузки":file.stored?"Локально":"На сервере"}</span></p>
                  <p className="text-xs text-[var(--muted)]">{formatSize(file.size)} · {file.mime_type}</p>
                </div>
                <button title="Предварительный просмотр" aria-label="Предварительный просмотр" disabled={exporting!==null || (file.id===null && !file.section)} onClick={()=>void exportFile(file,true)} className={iconButton+" disabled:opacity-50"}>{busy?<LoaderCircle size={17} className="animate-spin"/>:<Eye size={17}/>}</button>
                <button title={file.stored?"Сохранить вложение":"Скачать с сервера"} aria-label="Сохранить вложение" disabled={exporting!==null || (file.id===null && !file.section)} onClick={()=>void exportFile(file)} className={iconButton+" disabled:opacity-50"}><Download size={17}/></button>
              </div>;})}
            </div>
          </section>}
          <div className={`${compact?"hidden":"flex"} flex-wrap gap-2 border-t border-[var(--border)] pt-4`}>
            <button
              onClick={() => onReply(email, "reply")}
              className="flex items-center gap-2 rounded-lg border border-[var(--border)] px-4 py-2.5 text-sm text-[var(--text)] hover:bg-[var(--hover)]"
            >
              <Reply size={16} />
              Ответить
            </button>

            <button
              onClick={() => onReply(email, "forward")}
              className="flex items-center gap-2 rounded-lg border border-[var(--border)] px-4 py-2.5 text-sm text-[var(--text)] hover:bg-[var(--hover)]"
            >
              <Forward size={16} />
              Переслать
            </button>

            <button
              title={isSpam ? "Вернуть во входящие" : "Отметить как спам"}
              onClick={() => onMove(email.id, isSpam ? "inbox" : "spam")}
              className="flex items-center gap-2 rounded-lg border border-[var(--border)] px-3 text-sm text-[var(--muted)] hover:bg-[var(--hover)]"
            >
              {isSpam ? <ShieldCheck size={17} /> : <ShieldAlert size={17} />}
              {isSpam ? "Не спам — вернуть" : "Спам"}
            </button>
          </div>
        </article>
      </div>
    </section>
  );
}