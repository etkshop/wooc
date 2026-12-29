"use client";
import type { Label } from "./workspaceTypes";
import { isUrgentLabel } from "./workspaceTypes";
import DocumentIntelPanel, { type DocumentIntelData } from "./DocumentIntelPanel";
type OcrPageState = {id:number;pageNumber:number;rotation:number;confidence:number|null;status:string;text:string;blocks?:{id:number;index:number;text:string;confidence:number|null;bbox:number[]}[]};
type OcrRunState = {id:number;engine:string;version:string;language:string;status:string;attempts:number;error:string};
type DocumentIntelState = DocumentIntelData;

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
  AlertCircle,
  Sparkles,
} from "lucide-react";

import { invoke } from "@tauri-apps/api/core";
import { memo, useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { managerAvatarColor, isManagerLabel, type Email } from "./EmailList";
import type { Folder, RemoteFolder } from "./Sidebar";
import { folderDisplayName } from "./folderNames";
import { compactMailDocument } from "./compactMail";

const EMPTY_LABELS: Label[] = [];

function threadIds(e: Email): string[] {
  return [e.messageId, e.inReplyTo, e.references].flatMap(value => {
    const raw = (value ?? "").trim();
    const bracketed = Array.from(raw.matchAll(/<([^<>\s]+)>/g), m => m[1]);
    return bracketed.length ? bracketed : raw.split(/\s+/).filter(v => /^[^<>\s@]+@[^<>\s@]+$/.test(v));
  });
}

function buildThread(email: Email | null, resolvedThread: Email[] | undefined, allEmails: Email[]): Email[] {
  if (!email) return [];
  const candidates = (resolvedThread ?? allEmails).filter(e => e.account === email.account && e.id !== email.id);
  candidates.push(email);
  const byKey = new Map<string, Email[]>();
  for (const e of candidates) for (const key of new Set(threadIds(e))) {
    const bucket = byKey.get(key) ?? [];
    bucket.push(e);
    byKey.set(key, bucket);
  }
  const members = new Map<number, Email>([[email.id, email]]);
  const queue = [email];
  const visited = new Set<string>();
  for (let i = 0; i < queue.length; i++) for (const key of threadIds(queue[i])) {
    if (visited.has(key)) continue;
    visited.add(key);
    for (const e of byKey.get(key) ?? []) if (!members.has(e.id)) { members.set(e.id, e); queue.push(e); }
  }
  const unique = new Map<string, Email>();
  for (const e of members.values()) {
    const key = e.messageId?.trim().replace(/^<|>$/g, "") || `local:${e.id}`;
    if (!unique.has(key) || e.id === email.id) unique.set(key, e);
  }
  return [...unique.values()].sort((a, b) => (a.timestamp ?? 0) - (b.timestamp ?? 0) || a.id - b.id);
}

export type ConversationScope="dialog"|"contact"|"organization";
interface EmailViewProps {
  conversationScope?:ConversationScope;
  onConversationScope?:(scope:ConversationScope)=>void;
  historyEmails?:Email[];
  historyTitle?:string;
  historyLoading?:boolean;
  historyError?:string;
  historyHasMore?:boolean;
  onHistoryMore?:()=>void;
  ownAddresses?:string[];
  onContact?:()=>void;
  workspaceActions?:React.ReactNode;
  aiEnabled?: boolean;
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
  onRead?: (id: number) => void;
  onUrgent?: (email: Email) => void;
  onMove: (id: number, folder: Folder) => void;
  onReply: (email: Email, mode: "reply" | "all" | "forward") => void;
  labels?: Label[];
  mailLabels?: Label[];
  allMailLabels?: Record<number, Label[]>;
  mailManagers?: Record<number,string>;
  managerColors?: Record<string,string>;
  onToggleLabel?: (mailId: number, labelId: number, add: boolean) => void;
  onOpenRules?: () => void;
  // Controlled by the conversation card menu in compact mode.
  showQuote?: boolean;
  showSignature?: boolean;
  onToggleQuote?: () => void;
  onToggleSignature?: () => void;
  showOriginal?: boolean;
  focusAttachmentId?: number | null;
  onFocusAttachmentHandled?: () => void;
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

const menuItemClass =
  "flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-xs text-[var(--text)] hover:bg-[var(--hover)] disabled:opacity-40";

interface MessageMenuProps {
  email: Email;
  labels: Label[];
  mailLabels: Label[];
  folders: RemoteFolder[];
  isSpam: boolean;
  x: number;
  y: number;
  showOriginal: boolean;
  showQuotes: boolean;
  showSignature: boolean;
  onClose: () => void;
  onReply: (email: Email, mode: "reply" | "all" | "forward") => void;
  onMove: (id: number, folder: Folder) => void;
  onToggleLabel?: (mailId: number, labelId: number, add: boolean) => void;
  onStar: (id: number) => void;
  onUrgent?: (email: Email) => void;
  onRead?: (id: number) => void;
  onUnread: (id: number) => void;
  onToggleOriginal: () => void;
  onToggleQuotes: () => void;
  onOpenRules?: () => void;
}

function MessageMenu({
  email,
  labels,
  mailLabels,
  folders,
  isSpam,
  x,
  y,
  showOriginal,
  showQuotes,
  showSignature,
  onClose,
  onReply,
  onMove,
  onToggleLabel,
  onStar,
  onUrgent,
  onRead,
  onUnread,
  onToggleOriginal,
  onToggleQuotes,
  onOpenRules,
}: MessageMenuProps) {
  const [panel, setPanel] = useState<"root" | "move" | "labels">("root");
  const urgent = mailLabels.some(isUrgentLabel);
  const assignable = labels.filter(label => !isUrgentLabel(label));
  const left = typeof window === "undefined" ? x : Math.max(8, Math.min(x, window.innerWidth - 280));
  const top = typeof window === "undefined" ? y : Math.max(8, Math.min(y, window.innerHeight - 420));
  const moveFolders = folders.filter(f =>
    f.account === email.account &&
    f.name !== email.remote?.folder &&
    !f.attributes.some(a => /trash|archive|noselect/i.test(a)) &&
    !/(^|[/.])(trash|deleted|deleted items|archive|archives|корзина|удаленные|удалённые|архив)$/i.test(folderDisplayName(f.name, f.attributes, f.delimiter))
  );
  return (
    <div
      role="menu"
      data-mail-menu
      aria-label="Действия с письмом"
      className="fixed z-50 max-h-[min(70vh,480px)] w-[268px] overflow-y-auto rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--list)] p-1 text-xs shadow-[var(--elevation)]"
      style={{ left, top }}
      onClick={event => event.stopPropagation()}
    >
      {panel === "root" && <>
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onReply(email, "reply"); }}><Reply size={14} />Ответить</button>
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onReply(email, "all"); }}><ReplyAll size={14} />Ответить всем</button>
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onReply(email, "forward"); }}><Forward size={14} />Переслать</button>
        <div className="my-1 border-t border-[var(--border)]" />
        <button type="button" role="menuitem" disabled={!email.remote} className={menuItemClass} onClick={() => setPanel("move")}><FolderInput size={14} /><span className="flex-1">Переместить</span><span className="text-[var(--muted)]">›</span></button>
        <button type="button" role="menuitem" disabled={!onToggleLabel} className={menuItemClass} onClick={() => setPanel("labels")}><Tag size={14} /><span className="flex-1">Назначить метку</span><span className="text-[var(--muted)]">›</span></button>
        <button type="button" role="menuitemcheckbox" aria-checked={email.starred} className={menuItemClass} onClick={() => { onClose(); onStar(email.id); }}>
          <Star size={14} fill={email.starred ? "currentColor" : "none"} />
          <span className="flex-1">{email.starred ? "Убрать из важных" : "Важное"}</span>
          {email.starred && <span className="text-[var(--accent)]">✓</span>}
        </button>
        {onUrgent && <button type="button" role="menuitemcheckbox" aria-checked={urgent} className={menuItemClass} onClick={() => { onClose(); onUrgent(email); }}>
          <AlertCircle size={14} className="text-[var(--error)]" />
          <span className="flex-1" style={{ color: urgent ? "var(--error)" : undefined }}>Срочно</span>
          {urgent && <span className="text-[var(--error)]">✓</span>}
        </button>}
        <div className="my-1 border-t border-[var(--border)]" />
        {email.unread && onRead
          ? <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onRead(email.id); }}><MailOpen size={14} />Отметить прочитанным</button>
          : <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onUnread(email.id); }}><Mail size={14} />Отметить непрочитанным</button>}
        <div className="my-1 border-t border-[var(--border)]" />
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onToggleOriginal(); }}><MailOpen size={14} />{showOriginal ? "Скрыть полный оригинал" : "Показать полный оригинал"}</button>
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onToggleQuotes(); }}><ChevronDown size={14} />{showQuotes || showSignature ? "Скрыть цитаты и подпись" : "Показать цитаты и подпись"}</button>
        <div className="my-1 border-t border-[var(--border)]" />
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onMove(email.id, isSpam ? "inbox" : "spam"); }}>
          {isSpam ? <ShieldCheck size={14} /> : <ShieldAlert size={14} />}
          {isSpam ? "Не спам — вернуть во входящие" : "Отметить как спам"}
        </button>
        {onOpenRules && <button type="button" role="menuitem" className={menuItemClass} onClick={() => { onClose(); onOpenRules(); }}><Tag size={14} />Правила сортировки…</button>}
      </>}
      {panel === "move" && <>
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => setPanel("root")}>← Назад</button>
        <div className="px-2 py-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">Переместить в папку</div>
        {moveFolders.length === 0 && <p className="px-2 py-2 text-[var(--muted)]">Нет доступных папок для перемещения.</p>}
        {moveFolders.map(folder => <button type="button" role="menuitem" key={folder.name} className="block w-full truncate rounded px-2 py-1.5 text-left text-xs text-[var(--text)] hover:bg-[var(--hover)]" onClick={() => { onClose(); onMove(email.id, `mailbox:${JSON.stringify([folder.account, folder.name])}`); }}>{folderDisplayName(folder.name, folder.attributes, folder.delimiter)}</button>)}
      </>}
      {panel === "labels" && <>
        <button type="button" role="menuitem" className={menuItemClass} onClick={() => setPanel("root")}>← Назад</button>
        {assignable.length === 0 && <p className="px-2 py-2 text-[var(--muted)]">Меток пока нет. Создайте их в настройках.</p>}
        {assignable.map(label => {
          const assigned = mailLabels.some(item => item.id === label.id);
          return <button type="button" role="menuitemcheckbox" aria-checked={assigned} key={label.id} className="flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-xs hover:bg-[var(--hover)]" onClick={() => onToggleLabel?.(email.id, label.id, !assigned)}>
            <span className="h-2.5 w-2.5 rounded-full" style={{ background: label.color }} />
            <span className="min-w-0 flex-1 truncate">{label.name}</span>
            {assigned && <span className="text-[var(--accent)]">✓</span>}
          </button>;
        })}
      </>}
    </div>
  );
}

const EmailView = memo(EmailViewImpl);

function conversationDirection(e:Email,ownAddresses:string[],folders:RemoteFolder[]):"outgoing"|"incoming"|"unknown"{
  const raw=e.address.trim();
  const sender=(raw.match(/<([^<>]+)>\s*$/)?.[1]??raw).trim().toLowerCase();
  const own=new Set([...ownAddresses,e.account??""].map(a=>a.trim().toLowerCase()).filter(Boolean));
  if(own.has(sender)||e.folder==="local-sent"||folders.some(f=>f.account===e.account&&f.name===e.remote?.folder&&f.attributes.some(a=>/sent/i.test(a))))return "outgoing";
  return /^[^\s@<>]+@[^\s@<>]+$/.test(sender)?"incoming":"unknown";
}

interface ThreadMessageCardProps {
  email: Email;
  ownAddresses:string[];
  mailManagers: Record<number,string>;
  managerColors: Record<string,string>;
  isCurrent: boolean;
  expanded: boolean;
  menuOpen: boolean;
  labels: Label[];
  mailLabels: Label[];
  folders: RemoteFolder[];
  showQuote: boolean;
  showSignature: boolean;
  showOriginal: boolean;
  onToggle: (email: Email) => void;
  onOpenMenu: (event: React.MouseEvent<HTMLButtonElement>, emailId: number) => void;
  onToggleQuote: (emailId: number) => void;
  onToggleSignature: (emailId: number) => void;
  onLoad?: (email: Email) => void;
  onExportRemote: (email: Email, section: string, preview?: boolean) => Promise<boolean>;
  onStar: (id: number) => void;
  onUnread: (id: number) => void;
  onRead?: (id: number) => void;
  onUrgent?: (email: Email) => void;
  onMove: (id: number, folder: Folder) => void;
  onReply: (email: Email, mode: "reply" | "all" | "forward") => void;
  onToggleLabel?: (mailId: number, labelId: number, add: boolean) => void;
  onOpenRules?: () => void;
}

const ThreadMessageCard = memo(function ThreadMessageCard({
  email: e,
  ownAddresses,
  mailManagers,managerColors,
  isCurrent,
  expanded: isExpanded,
  menuOpen,
  labels,
  mailLabels: labelsFor,
  folders,
  showQuote,
  showSignature,
  showOriginal,
  onToggle,
  onOpenMenu,
  onToggleQuote,
  onToggleSignature,
  onLoad,
  onExportRemote,
  onStar,
  onUnread,
  onRead,
  onUrgent,
  onMove,
  onReply,
  onToggleLabel,
  onOpenRules,
}: ThreadMessageCardProps) {
  const direction=conversationDirection(e,ownAddresses,folders);
  const outgoing=direction==="outgoing",unknown=direction==="unknown";
  const isSpam = folders.some(f => f.account === e.account && f.name === e.remote?.folder && f.attributes.some(a => /junk/i.test(a)));
  const count = e.attachments?.length;
  const urgent = labelsFor.some(isUrgentLabel);
  const toggleThis = useCallback(() => onToggle(e), [onToggle, e]);
  const toggleThisQuote = useCallback(() => onToggleQuote(e.id), [onToggleQuote, e.id]);
  const toggleThisSignature = useCallback(() => onToggleSignature(e.id), [onToggleSignature, e.id]);
  const iconButton = "rounded-lg p-2 text-[var(--muted)] transition-colors hover:bg-[var(--hover)] hover:text-[var(--text)]";
  return <article id={`thread-message-${e.id}`} className={`mb-3 min-w-0 rounded-xl border shadow-[var(--elevation-sm)] ${outgoing ? "ml-[clamp(12px,6%,56px)] rounded-tr-sm border-r-2 border-r-[var(--border-strong)] bg-[var(--dialog-outgoing)]" : "mr-[clamp(12px,6%,56px)] rounded-tl-sm border-l-2 border-l-[var(--border-strong)] bg-[var(--dialog-incoming)]"} ${isCurrent ? "border-[var(--dialog-selected)] ring-1 ring-[var(--dialog-selected)]/40" : "border-y-[var(--border)] " + (outgoing ? "border-l-[var(--border)]" : "border-r-[var(--border)]")}`}>
    <div className="flex items-start gap-2 px-3 py-2">
      <button type="button" className="flex min-w-0 flex-1 flex-col gap-1 text-left" onClick={toggleThis} aria-expanded={isExpanded}>
        <span className="flex w-full items-center justify-between gap-2 text-sm text-[var(--text)]">
          <span className="flex min-w-0 items-center gap-2">
            <span className={`shrink-0 text-xs ${outgoing ? "text-[var(--muted)]" : "text-[var(--text)]"}`}>{outgoing ? "↗ Исходящее" : unknown?"Направление неизвестно":"↙ Входящее"}</span>
            <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[10px] font-semibold text-white" style={{ backgroundColor: managerAvatarColor(mailManagers[e.id],managerColors) }}>{e.avatar}</span>
            <span className="truncate font-medium" title={outgoing?(e.to??[]).join(", "):e.address}>{outgoing&&(e.to??[]).length?"Кому: "+e.to!.join(", "):e.sender}</span>
            {urgent && <span className="shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium text-white" style={{ background: "var(--error)" }}>Срочно</span>}
          </span>
          <span className="shrink-0 text-xs text-[var(--muted)]">{e.date}</span>
        </span>
        <span className="flex w-full flex-wrap items-center gap-2 text-xs text-[var(--muted)]">
          <span>{folderDisplayName(e.remote?.folder ?? e.folder).split(/[/.]/).filter(Boolean).pop()}</span>
          {(count ? count > 0 : e.attachment) && <span className="flex items-center gap-1" title="Вложения"><Paperclip size={13} />{count || ""}</span>}
          {mailManagers[e.id]&&<span className="rounded-full px-1.5 py-0.5 text-[10px] font-medium text-white" style={{background:managerAvatarColor(mailManagers[e.id],managerColors)}}>{mailManagers[e.id]}</span>}
          {labelsFor.filter(l => !isUrgentLabel(l)&&!isManagerLabel(l)).map(label => <span key={label.id} className="rounded-full px-1.5 py-0.5 text-[10px] font-medium text-white" style={{ background: label.color }}>{label.name}</span>)}
          <span className="ml-auto" title={isExpanded ? "Свернуть" : "Раскрыть"}>{isExpanded ? <ChevronUp size={14}/> : <ChevronDown size={14}/>}</span>
        </span>
        <span className="block w-full truncate text-xs font-medium" title={e.subject}>{e.subject}</span>
        {!isExpanded && <span className="line-clamp-2 text-xs leading-5 text-[var(--text)]">{e.preview || "Раскрыть письмо"}</span>}
      </button>
      <div className="relative shrink-0" data-mail-menu>
        <button type="button" aria-label="Действия с письмом" title="Действия с письмом" aria-haspopup="menu" aria-expanded={menuOpen} className={iconButton + " !p-1.5"} onClick={event => onOpenMenu(event, e.id)}><MoreHorizontal size={18} /></button>
      </div>
    </div>
    {isExpanded && <div className="border-t border-[var(--border)]">
      <EmailView compact email={e} mailManagers={mailManagers} managerColors={managerColors} onClose={toggleThis} isSpam={isSpam} folders={folders} onExportRemote={onExportRemote} onStar={onStar} onUnread={onUnread} onRead={onRead} onUrgent={onUrgent} onMove={onMove} onReply={onReply} labels={labels} mailLabels={labelsFor} onToggleLabel={onToggleLabel} onOpenRules={onOpenRules} showQuote={showQuote} showSignature={showSignature} onToggleQuote={toggleThisQuote} onToggleSignature={toggleThisSignature} showOriginal={showOriginal} />
    </div>}
  </article>;
});

function EmailViewImpl({
  email,onContact,workspaceActions,
  aiEnabled=false,
  compact=false,mode="mail",onMode,allEmails=[],resolvedThread,onLoad,
  conversationScope="dialog",onConversationScope,historyEmails=[],historyTitle="",historyLoading=false,historyError="",historyHasMore=false,onHistoryMore,ownAddresses=[],
  onClose,
  isSpam,
  folders,
  onExportRemote,
  onStar,
  onUnread,
  onRead,
  onUrgent,
  onMove,
  onReply,
  labels = [],
  mailLabels = [],
  allMailLabels = {},
  mailManagers = {},managerColors = {},
  onToggleLabel,
  onOpenRules,
  showQuote: controlledShowQuote,
  showSignature: controlledShowSignature,
  onToggleQuote,
  onToggleSignature,
  showOriginal = false,
  focusAttachmentId = null,
  onFocusAttachmentHandled,
}: EmailViewProps) {
  const light=useSyncExternalStore(subscribeTheme,getTheme,serverTheme);
  const viewIdentity=email ? (email.outgoingId ? JSON.stringify([email.account,"outgoing",email.outgoingId]) : JSON.stringify([email.account,"mail",email.id])) : null;
  const [documentsOnly,setDocumentsOnly]=useState(false);
  useEffect(()=>setDocumentsOnly(false),[viewIdentity]);
  const [labelsOpen,setLabelsOpen]=useState(false);
  useEffect(()=>setLabelsOpen(false),[email?.id]);
  const [exporting,setExporting]=useState<string|null>(null);
  const [exportError,setExportError]=useState("");
  const [exportErrorKey,setExportErrorKey]=useState("");
  const [localPreview,setLocalPreview]=useState<{url:string;name:string;mime:string;emailId:number;viewIdentity:string|null;attachmentId:number|null;operationId?:string;partPath?:string}|null>(null);
  useEffect(()=>()=>{if(localPreview)URL.revokeObjectURL(localPreview.url);},[localPreview]);
  useEffect(()=>setLocalPreview(null),[viewIdentity]);
  const [ocrState,setOcrState]=useState<{attachmentId:number;filename:string;loading:boolean;error:string;saving:number|null;runs:OcrRunState[];pages:OcrPageState[]}|null>(null);
  const [docIntelState,setDocIntelState]=useState<{attachmentId:number;filename:string;loading:boolean;error:string;data:DocumentIntelState|null}|null>(null);
  const [aiAnalysisState,setAiAnalysis]=useState<{identity:string|null;loading:boolean;error:string;data:Record<string,unknown>|null}|null>(null);
  const aiAnalysis=aiAnalysisState?.identity===viewIdentity?aiAnalysisState:null;
  const aiRequest=useRef(0);
  const aiInFlight=useRef(false);
  useEffect(()=>{aiRequest.current++;aiInFlight.current=false;setOcrState(null);setDocIntelState(null);setAiAnalysis(null);return()=>{aiRequest.current++;aiInFlight.current=false;};},[viewIdentity]);
  const runAiAnalysis=async(force=false)=>{
    if(!email||aiAnalysis?.loading||aiInFlight.current)return;
    const request=++aiRequest.current;
    aiInFlight.current=true;
    const identity=viewIdentity;
    setAiAnalysis({identity,loading:true,error:"",data:null});
    try{
      const data=await invoke<Record<string,unknown>>("ai_analyze_mail",{mailId:email.id,style:null,force});
      if(request===aiRequest.current){aiInFlight.current=false;setAiAnalysis({identity,loading:false,error:"",data});}
    }catch(error){if(request===aiRequest.current){aiInFlight.current=false;setAiAnalysis({identity,loading:false,error:String(error),data:null});}}
  };
  const openDocIntel=async(file:NonNullable<Email["attachments"]>[number])=>{
    if(file.id===null)return;
    setDocIntelState({attachmentId:file.id,filename:file.filename,loading:true,error:"",data:null});
    try{
      const data=await invoke<DocumentIntelState>("document_intel_get",{attachmentId:file.id});
      setDocIntelState(old=>old&&old.attachmentId===file.id?{...old,loading:false,data}:old);
    }catch(error){
      setDocIntelState(old=>old&&old.attachmentId===file.id?{...old,loading:false,error:String(error)}:old);
    }
  };
  useEffect(()=>{
    if(!email||focusAttachmentId==null)return;
    const file=email.attachments?.find(item=>item.id===focusAttachmentId);
    if(!file)return;
    setDocumentsOnly(true);
    void openDocIntel(file);
    onFocusAttachmentHandled?.();
  },[email?.attachments,focusAttachmentId,viewIdentity]);
  const openOcr=async(file:NonNullable<Email["attachments"]>[number])=>{
    if(file.id===null)return;
    setOcrState({attachmentId:file.id,filename:file.filename,loading:true,error:"",saving:null,runs:[],pages:[]});
    try{
      const state=await invoke<{runs:OcrRunState[];pages:OcrPageState[]}>("ocr_attachment_state",{attachmentId:file.id});
      setOcrState(old=>old&&old.attachmentId===file.id?{...old,loading:false,runs:state.runs??[],pages:state.pages??[]}:old);
    }catch(error){
      setOcrState(old=>old&&old.attachmentId===file.id?{...old,loading:false,error:String(error)}:old);
    }
  };
  const updateOcrText=(pageId:number,text:string)=>setOcrState(old=>old?{...old,pages:old.pages.map(page=>page.id===pageId?{...page,text}:page)}:old);
  const saveOcrPage=async(pageId:number,text:string,status:string)=>{
    setOcrState(old=>old?{...old,saving:pageId,error:""}:old);
    try{
      const updated=await invoke<OcrPageState>("ocr_review_page",{pageId,text,status});
      setOcrState(old=>old?{...old,saving:null,pages:old.pages.map(page=>page.id===pageId?updated:page)}:old);
    }catch(error){
      setOcrState(old=>old?{...old,saving:null,error:String(error)}:old);
    }
  };
  const exportFile=async(file: NonNullable<Email["attachments"]>[number], preview=false)=>{
    const key=String(file.id ?? file.section);
    // WKWebView does not reliably render PDF blobs in a sandboxed iframe.
    // Use the existing native Quick Look path directly; only raster images
    // use the inline preview, with the same size limit for local sent mail.
    const inlineImage=preview && file.size>=0 && file.size<=16777216 && ["image/png","image/jpeg","image/gif","image/webp"].includes(file.mime_type.toLowerCase()) && !/\.pdf$/i.test(file.filename);
    setExporting(key);setExportError("");setExportErrorKey("");
    try {
      const local= email?.outgoingId && file.section && (!email.remote || file.section.startsWith("local-sent:")) ? {operationId:email.outgoingId,partPath:file.section.replace(/^local-sent:/,"")}:null;
      if(local && email){
        if(inlineImage){
          const bytes=await invoke<number[]>("preview_local_sent_attachment",local);
          const mime=file.mime_type.toLowerCase();
          setLocalPreview({url:URL.createObjectURL(new Blob([new Uint8Array(bytes)],{type:mime})),name:file.filename,mime,emailId:email.id,viewIdentity,attachmentId:null,...local});
        }else await invoke<boolean>("export_local_sent_attachment",{...local,preview});
      } else if(inlineImage && email && file.id!==null) {
      const bytes=await invoke<number[]>("preview_attachment_bytes",{id:file.id});
      const mime=file.mime_type.toLowerCase();
      setLocalPreview({url:URL.createObjectURL(new Blob([new Uint8Array(bytes)],{type:mime})),name:file.filename,mime,emailId:email.id,viewIdentity,attachmentId:file.id});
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
  const [localShowQuote,setLocalShowQuote]=useState(false);
  const [localShowSignature,setLocalShowSignature]=useState(false);
  useEffect(()=>setLocalShowQuote(false),[email?.id]);
  useEffect(()=>setLocalShowSignature(false),[email?.id]);
  const quoteVisible = controlledShowQuote ?? localShowQuote;
  const signatureVisible = controlledShowSignature ?? localShowSignature;
  const toggleLocalQuote = useCallback(() => setLocalShowQuote(value => !value), []);
  const toggleLocalSignature = useCallback(() => setLocalShowSignature(value => !value), []);
  const toggleQuote = onToggleQuote ?? toggleLocalQuote;
  const toggleSignature = onToggleSignature ?? toggleLocalSignature;
  const [menu,setMenu] = useState<{emailId:number;x:number;y:number}|null>(null);
  const [threadMenu,setThreadMenu] = useState<{x:number;y:number}|null>(null);
  const [showQuotes,setShowQuotes] = useState<Set<number>>(new Set());
  const [showSignatures,setShowSignatures] = useState<Set<number>>(new Set());
  const [showOriginals,setShowOriginals] = useState<Set<number>>(new Set());
  useEffect(()=>{setMenu(null);setThreadMenu(null);},[email?.id,mode]);
  useEffect(()=>{setShowQuotes(new Set());setShowSignatures(new Set());setShowOriginals(new Set());},[email?.id,mode]);
  useEffect(()=>{
    if(!menu&&!threadMenu)return;
    const close=(event:MouseEvent)=>{const target=event.target as HTMLElement|null;if(target?.closest("[data-mail-menu]")||target?.closest("[data-thread-menu]"))return;setMenu(null);setThreadMenu(null);};
    const key=(event:KeyboardEvent)=>{if(event.key==="Escape"){event.preventDefault();event.stopPropagation();setMenu(null);setThreadMenu(null);}};
    window.addEventListener("mousedown",close);
    window.addEventListener("keydown",key,true);
    return()=>{window.removeEventListener("mousedown",close);window.removeEventListener("keydown",key,true);};
  },[menu,threadMenu]);
  useEffect(()=>{
    const frame=htmlFrame.current;
    if(!frame)return;
    let observer:ResizeObserver|undefined;
    let pending:number|null=null;
    let width=-1;
    const measure=()=>{
      if(pending!==null)return;
      pending=requestAnimationFrame(()=>{
        pending=null;
        const doc=frame.contentDocument;
        const body=doc?.body;
        if(!doc||!body)return;
        const bounds=body.getBoundingClientRect();
        const range=doc.createRange();
        range.selectNodeContents(body);
        const content=range.getBoundingClientRect();
        const root=doc.documentElement;
        const overflow=root.scrollHeight>root.clientHeight?root.scrollHeight:0;
        const height=Math.max(80,Math.ceil(bounds.height),body.scrollHeight,Math.ceil(content.bottom-bounds.top)+4,overflow);
        setHtmlHeight(old=>old===height?old:height);
      });
    };
    const load=()=>{
      observer?.disconnect();
      const body=frame.contentDocument?.body;
      if(!body)return;
      width=-1;
      observer=new ResizeObserver(entries=>{
        let changed=false;
        for(const entry of entries){
          if(entry.target===frame){
            const next=entry.contentRect.width;
            if(next!==width){width=next;changed=true;}
          }else{changed=true;}
        }
        if(changed)measure();
      });
      observer.observe(body);
      observer.observe(frame);
      measure();
    };
    frame.addEventListener("load",load);load();
    return()=>{
      frame.removeEventListener("load",load);
      observer?.disconnect();
      if(pending!==null)cancelAnimationFrame(pending);
    };
  },[email?.id,email?.html,textMode,compact,mode,showOriginal,light]);
  useEffect(() => { setTextMode(compact); }, [email?.id,compact]);
  const [directionFilter,setDirectionFilter]=useState<"all"|"incoming"|"outgoing">("all");
  const [expanded,setExpanded]=useState<Set<number>>(new Set());
  useEffect(()=>{setExpanded(new Set(email?[email.id]:[]));setMenu(null);setThreadMenu(null);setDirectionFilter("all");},[email?.id,mode,conversationScope]);
  const expandedRef=useRef(expanded);
  expandedRef.current=expanded;
  const conversationMessages=useMemo(()=>{
    if(mode!=="dialog")return [];
    if(conversationScope==="dialog")return buildThread(email,resolvedThread,allEmails);
    const unique=new Map<string,Email>();
    for(const e of historyEmails){
      const key=JSON.stringify([e.account,e.messageId?.trim().replace(/^<|>$/g,"")||e.id]);
      if(!unique.has(key)||e.id===email?.id)unique.set(key,e);
    }
    return [...unique.values()].sort((a,b)=>(a.timestamp??0)-(b.timestamp??0)||a.id-b.id);
  },[email,resolvedThread,allEmails,mode,conversationScope,historyEmails]);
  const thread=useMemo(()=>directionFilter==="all"?conversationMessages:conversationMessages.filter(e=>conversationDirection(e,ownAddresses,folders)===directionFilter),[conversationMessages,directionFilter,ownAddresses,folders]);
  const hideCompactQuotes=compact&&!showOriginal&&!quoteVisible;
  const hideCompactSignatures=compact&&!showOriginal&&!signatureVisible;
  const htmlDocument=useMemo(()=>email?.html?compactMailDocument(email.html,light,hideCompactQuotes,hideCompactSignatures):"",[email?.html,light,hideCompactQuotes,hideCompactSignatures]);
  const mailHtmlDocument=useMemo(()=>email?.html?compactMailDocument(email.html,light,false,false):"",[email?.html,light]);
  const toggleMessage=useCallback((target:Email)=>{
    const opening=!expandedRef.current.has(target.id);
    setExpanded(old=>{
      const next=new Set(old);
      if(opening)next.add(target.id);else next.delete(target.id);
      return next;
    });
    if(opening)onLoad?.(target);
  },[onLoad]);
  const openMenu=useCallback((event:React.MouseEvent<HTMLButtonElement>,emailId:number)=>{
    event.stopPropagation();
    const rect=event.currentTarget.getBoundingClientRect();
    setThreadMenu(null);
    setMenu({emailId,x:rect.right-268,y:rect.bottom+4});
  },[]);
  const toggleQuoteFor=useCallback((emailId:number)=>{
    setShowQuotes(old=>{const next=new Set(old);if(next.has(emailId))next.delete(emailId);else next.add(emailId);return next;});
  },[]);
  const toggleSignatureFor=useCallback((emailId:number)=>{
    setShowSignatures(old=>{const next=new Set(old);if(next.has(emailId))next.delete(emailId);else next.add(emailId);return next;});
  },[]);
  const toggleOriginal=useCallback((emailId:number)=>{
    setShowOriginals(old=>{const next=new Set(old);if(next.has(emailId))next.delete(emailId);else next.add(emailId);return next;});
    setExpanded(old=>new Set(old).add(emailId));
  },[]);
  const openThreadMenu=useCallback((event:React.MouseEvent<HTMLButtonElement>)=>{
    const rect=event.currentTarget.getBoundingClientRect();
    setMenu(null);
    setThreadMenu({x:rect.right-220,y:rect.bottom+4});
  },[]);
  useEffect(()=>{
    if(mode!=="dialog"||!email)return;
    const frame=requestAnimationFrame(()=>document.getElementById(`thread-message-${email.id}`)?.scrollIntoView({block:"nearest"}));
    return ()=>cancelAnimationFrame(frame);
  },[email?.id,mode,conversationScope]);

  function attachmentGlyph(file:NonNullable<Email["attachments"]>[number]){
    const mime=file.mime_type.toLowerCase();
    const name=file.filename.toLowerCase();
    if(mime.startsWith("image/"))return {Icon:FileImage,cls:"text-[var(--accent)]"};
    if(mime==="application/pdf"||name.endsWith(".pdf")||name.endsWith(".doc")||name.endsWith(".docx")||name.endsWith(".txt")||name.endsWith(".rtf"))return {Icon:FileText,cls:"text-[var(--error)]"};
    if(name.endsWith(".xls")||name.endsWith(".xlsx")||name.endsWith(".csv")||mime.includes("spreadsheet"))return {Icon:FileSpreadsheet,cls:"text-[var(--success)]"};
    if(name.endsWith(".zip")||name.endsWith(".rar")||name.endsWith(".7z")||name.endsWith(".gz"))return {Icon:FileArchive,cls:"text-[var(--warning)]"};
    return {Icon:File,cls:"text-[var(--muted)]"};
  }
  function formatSize(size:number){return size<0?"Размер не определён":size<1024?size+" Б":size<1048576?(size/1024).toFixed(1)+" КБ":(size/1048576).toFixed(1)+" МБ";}

  if(email && localPreview && localPreview.viewIdentity===viewIdentity){
    return <section className="flex h-full min-h-0 flex-col bg-[var(--background)] text-[var(--text)]">
      <header className="flex shrink-0 items-center gap-2 border-b border-[var(--border)] p-2"><button onClick={()=>setLocalPreview(null)} className={iconButton} title="Назад" aria-label="Назад"><X size={18}/></button><span className="min-w-0 flex-1 truncate text-sm font-medium" title={localPreview.name}>{localPreview.name}</span><button className={iconButton} title="Открыть системным просмотрщиком" onClick={()=>{void (localPreview.operationId && localPreview.partPath ? invoke("export_local_sent_attachment",{operationId:localPreview.operationId,partPath:localPreview.partPath,preview:true}) : invoke("export_attachment",{id:localPreview.attachmentId,preview:true})).catch(()=>setExportError("Не удалось открыть файл"));}}><Eye size={16}/></button></header>
      {exportError&&<p role="alert" className="p-2 text-xs text-[var(--error)]">{exportError}</p>}
      <div className="min-h-0 flex-1 overflow-auto"><img src={localPreview.url} alt={localPreview.name} className="mx-auto max-w-full object-contain" onError={()=>setExportError("Не удалось показать изображение. Откройте его системным просмотрщиком.")}/></div>
    </section>;
  }
  if(email && documentsOnly && email.attachments?.length){
    return <section className="flex h-full min-h-0 flex-col bg-[var(--background)] text-[var(--text)]">
      <header className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--border)] p-3"><button onClick={()=>setDocumentsOnly(false)} className="rounded border border-[var(--border)] px-3 py-2 text-xs hover:bg-[var(--hover)]">← К письму</button><span className="text-sm font-semibold">Документы ({email.attachments.length})</span></header>
      <div className="min-h-0 flex-1 overflow-y-auto p-4"><p className="mb-4 break-words text-sm text-[var(--muted)]">{email.subject}</p>
      {exportError&&<p role="alert" className="mb-3 text-sm text-[var(--error)]">{exportError}</p>}
      <div className="divide-y divide-[var(--border)] rounded-md border border-[var(--border)]">{email.attachments.map((file,index)=>{const {Icon,cls}=attachmentGlyph(file);const key=String(file.id ?? file.section);const busy=exporting===key;return <article key={file.id??file.section??index} className="flex min-w-0 items-center gap-2 px-2 py-1.5 hover:bg-[var(--hover)]"><span className="flex h-8 w-8 shrink-0 items-center justify-center rounded bg-[var(--surface)]"><Icon size={17} className={cls}/></span><div className="min-w-0 flex-1"><h3 className="truncate text-sm font-medium"><button type="button" title={file.filename} disabled={exporting!==null||(file.id===null&&!file.section)} onClick={()=>void exportFile(file,true)} className="max-w-full truncate text-left hover:underline disabled:opacity-50">{file.filename}</button></h3><p className="truncate text-[11px] text-[var(--muted)]">{formatSize(file.size)} · {busy?"Загрузка…":exportErrorKey===key?"Ошибка загрузки":file.stored?"Локальный файл":"На сервере"}</p></div><button title="Открыть" aria-label={"Открыть "+file.filename} disabled={exporting!==null||(file.id===null&&!file.section)} onClick={()=>void exportFile(file,true)} className="shrink-0 rounded p-1.5 hover:bg-[var(--selected)] disabled:opacity-50">{busy?<LoaderCircle size={16} className="animate-spin"/>:<Eye size={16}/>}</button><button title="Сохранить" aria-label={"Сохранить "+file.filename} disabled={exporting!==null||(file.id===null&&!file.section)} onClick={()=>void exportFile(file)} className="shrink-0 rounded p-1.5 hover:bg-[var(--selected)] disabled:opacity-50"><Download size={16}/></button>{file.id!==null&&/\.(pdf|png|jpe?g|tiff?)$/i.test(file.filename)&&<button title="Проверка OCR" aria-label={"Проверка OCR "+file.filename} disabled={ocrState?.loading} onClick={()=>void openOcr(file)} className="shrink-0 rounded px-2 py-1.5 text-[11px] hover:bg-[var(--selected)] disabled:opacity-50">OCR</button>}{file.id!==null&&/\.(pdf|docx?|xlsx?)$/i.test(file.filename)&&<button title="Классификация и реквизиты" aria-label={"Анализ документа "+file.filename} disabled={docIntelState?.loading} onClick={()=>void openDocIntel(file)} className="shrink-0 rounded px-2 py-1.5 text-[11px] hover:bg-[var(--selected)] disabled:opacity-50">Анализ</button>}</article>;})}</div>
      {docIntelState&&<DocumentIntelPanel
        attachmentId={docIntelState.attachmentId}
        filename={docIntelState.filename}
        loading={docIntelState.loading}
        error={docIntelState.error}
        data={docIntelState.data}
        onData={data=>setDocIntelState(old=>old?{...old,data}:old)}
        onClose={()=>setDocIntelState(null)}
        onError={error=>setDocIntelState(old=>old?{...old,error}:old)}
      />}
      {ocrState&&<section className="mt-4 rounded-md border border-[var(--border)] bg-[var(--surface)] p-3 text-xs" aria-label="Проверка OCR">
        <div className="mb-2 flex items-center justify-between gap-2"><h3 className="min-w-0 truncate text-sm font-medium">OCR · {ocrState.filename}</h3><button type="button" onClick={()=>setOcrState(null)} className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]" aria-label="Закрыть проверку OCR">Закрыть</button></div>
        {ocrState.loading&&<p role="status" className="text-[var(--muted)]">Загрузка страниц OCR…</p>}
        {ocrState.error&&<p role="alert" className="mb-2 text-[var(--error)]">{ocrState.error}</p>}
        {!ocrState.loading&&<div className="mb-2 space-y-1">{ocrState.runs.map(run=><p key={run.id} className="text-[var(--muted)]">{run.engine} {run.version} · {run.language} · {run.status==="completed"?"готово":run.status==="failed"?"ошибка (попыток: "+run.attempts+")":run.status}{run.error?" · "+run.error:""}</p>)}{ocrState.runs.length===0&&<p className="text-[var(--muted)]">OCR ещё не запускался для этого вложения (нужна папка с режимом обработки и локальный Tesseract).</p>}</div>}
        {ocrState.pages.map(page=><article key={page.id} className="mb-3 rounded border border-[var(--border)] p-2">
          <div className="mb-1 flex flex-wrap items-center gap-2"><span className="font-medium">Страница {page.pageNumber}</span><span className="text-[var(--muted)]">{page.confidence!==null?"уверенность "+Math.round(page.confidence)+"%":"нет текста"}{page.rotation?` · поворот ${page.rotation}°`:""}</span><span className={page.status==="verified"?"text-[var(--success)]":page.status==="rejected"?"text-[var(--error)]":"text-[var(--muted)]"}>{page.status==="verified"?"подтверждено":page.status==="rejected"?"отклонено":"авто"}</span></div>
          <textarea aria-label={`Текст OCR страницы ${page.pageNumber}`} className="min-h-28 w-full rounded border border-[var(--border)] bg-[var(--input)] p-2 text-xs text-[var(--text)]" value={page.text} disabled={ocrState.saving===page.id} onChange={event=>updateOcrText(page.id,event.target.value)}/>
        <div className="mt-2 flex flex-wrap gap-2"><button type="button" disabled={ocrState.saving===page.id} onClick={()=>void saveOcrPage(page.id,page.text,"verified")} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">{ocrState.saving===page.id?"Сохранение…":"Сохранить и подтвердить"}</button><button type="button" disabled={ocrState.saving===page.id} onClick={()=>void saveOcrPage(page.id,page.text,"rejected")} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">Отклонить</button><button type="button" disabled={ocrState.saving===page.id} onClick={()=>void saveOcrPage(page.id,page.text,"auto")} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">Вернуть в авто</button></div>
        </article>)}
      </section>}
      </div>
    </section>;
  }
  if(email && mode==="dialog"){
    const activeIndex = thread.findIndex(e => expanded.has(e.id));
    const currentIndex = activeIndex >= 0 ? activeIndex : thread.findIndex(e => e.id === email.id);
    const goTo = (index:number) => {
      const target = thread[Math.max(0, Math.min(thread.length - 1, index))];
      if (!target) return;
      setExpanded(new Set([target.id]));
      onLoad?.(target);
      requestAnimationFrame(() => document.getElementById(`thread-message-${target.id}`)?.scrollIntoView({ block: "start" }));
    };
    const toggleReveal = (emailId:number) => {
      const has = showQuotes.has(emailId) || showSignatures.has(emailId);
      setShowQuotes(old => { const next = new Set(old); if (has) next.delete(emailId); else next.add(emailId); return next; });
      setShowSignatures(old => { const next = new Set(old); if (has) next.delete(emailId); else next.add(emailId); return next; });
    };
    const menuEmail = menu ? thread.find(e => e.id === menu.emailId) ?? (email.id === menu.emailId ? email : null) : null;
    const menuLabelsFor = menuEmail ? (menuEmail.id === email.id ? mailLabels : allMailLabels[menuEmail.id] ?? EMPTY_LABELS) : EMPTY_LABELS;
    return <section className="relative flex h-full min-w-0 flex-col bg-[var(--background)]">
      <header className="flex min-h-11 shrink-0 flex-wrap items-center gap-0.5 border-b border-[var(--border)] px-2 py-1 text-xs">
        {onMode&&<div role="group" aria-label="Режим просмотра" className="mr-1 flex shrink-0 items-center rounded-md border border-[var(--border)] p-0.5 text-xs">
          <button type="button" aria-pressed={false} className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>onMode("mail")}>Письмо</button>
          <button type="button" aria-pressed={true} className="rounded bg-[var(--selected)] px-2 py-1 text-[var(--text)]" onClick={()=>onMode("dialog")}>Переписка</button>
        </div>}
        <span className="text-[var(--muted)]">{thread.length} {thread.length%100>=11&&thread.length%100<=14?"писем":thread.length%10===1?"письмо":thread.length%10>=2&&thread.length%10<=4?"письма":"писем"}</span>
        <button type="button" className={iconButton} title="Предыдущее письмо" aria-label="Предыдущее письмо" onClick={()=>goTo(currentIndex-1)}>↑</button>
        <button type="button" className={iconButton} title="Следующее письмо" aria-label="Следующее письмо" onClick={()=>goTo(currentIndex+1)}>↓</button>
        <div className="relative" data-thread-menu>
          <button type="button" className={iconButton} title="Действия разговора" aria-label="Действия разговора" aria-haspopup="menu" aria-expanded={!!threadMenu} onClick={openThreadMenu}><MoreHorizontal size={18}/></button>
          {threadMenu&&<div role="menu" className="fixed z-50 w-52 rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--list)] p-1 text-xs shadow-[var(--elevation)]" style={{left:Math.max(8,Math.min(threadMenu.x,window.innerWidth-220)),top:Math.max(8,Math.min(threadMenu.y,window.innerHeight-130))}}>
            {conversationScope==="dialog"&&<button type="button" role="menuitem" className={menuItemClass} onClick={()=>{setThreadMenu(null);const was=expandedRef.current;setExpanded(new Set(thread.map(e=>e.id)));thread.forEach(e=>{if(!was.has(e.id))onLoad?.(e);});}}>Раскрыть все</button>}
            <button type="button" role="menuitem" className={menuItemClass} onClick={()=>{setThreadMenu(null);setExpanded(new Set());}}>Свернуть все</button>
          </div>}
        </div>
        {workspaceActions??(onContact&&<button type="button" title="Карточка клиента" aria-label="Карточка клиента" onClick={onContact} className={iconButton}><UserRound size={17}/></button>)}
        <button type="button" aria-label="Закрыть письмо" title="Закрыть письмо" className={iconButton+" ml-auto"} onClick={onClose}><X size={18}/></button>
      </header>
      <div className="shrink-0 border-b border-[var(--border)] px-3 py-2 space-y-2">
        {onConversationScope&&<div role="group" aria-label="Масштаб переписки" className="flex flex-wrap gap-1">{([["dialog","Диалог"],["contact","С контактом"],["organization","С организацией"]] as const).map(([scope,label])=><button type="button" key={scope} aria-pressed={conversationScope===scope} className={`rounded px-2.5 py-1 text-xs ${conversationScope===scope?"bg-[var(--selected)] font-medium":"text-[var(--muted)] hover:bg-[var(--hover)]"}`} onClick={()=>onConversationScope(scope)}>{label}</button>)}</div>}
        <div className="flex flex-wrap items-center gap-1" aria-label="Направление писем">{([["all","Все"],["incoming","Входящие"],["outgoing","Исходящие"]] as const).map(([id,label])=><button type="button" key={id} aria-pressed={directionFilter===id} className={`rounded px-2 py-1 text-[11px] ${directionFilter===id?"bg-[var(--selected)] font-medium":"text-[var(--muted)] hover:bg-[var(--hover)]"}`} onClick={()=>setDirectionFilter(id)}>{label}</button>)}{conversationScope!=="dialog"&&directionFilter!=="all"&&<span className="text-[10px] text-[var(--muted)]">По загруженным письмам</span>}</div>
        <h1 className="truncate text-sm font-semibold text-[var(--text)]" title={conversationScope==="dialog"?email.subject:historyTitle}>{conversationScope==="dialog"?email.subject:historyTitle||"Переписка"}</h1>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto p-3"><div className="mx-auto max-w-4xl">
        {conversationScope!=="dialog"&&<>{historyError&&<p role="alert" className="mb-2 text-xs text-[var(--error)]">{historyError}</p>}{historyHasMore&&!historyLoading&&<button type="button" onClick={onHistoryMore} className="mb-3 w-full rounded border border-[var(--border)] px-3 py-2 text-xs hover:bg-[var(--hover)]">Загрузить более ранние письма</button>}{historyLoading&&<p role="status" className="mb-2 text-xs text-[var(--muted)]">Загрузка переписки…</p>}{!historyLoading&&!historyError&&!thread.length&&<p className="text-xs text-[var(--muted)]">{directionFilter==="all"?"Нет писем в локальном архиве.":"В загруженной истории нет писем выбранного направления."}</p>}</>}
        {conversationScope==="dialog"&&!thread.length&&<p className="text-xs text-[var(--muted)]">Нет писем выбранного направления.</p>}
        {thread.map(e=>
        <ThreadMessageCard key={e.id} email={e} ownAddresses={ownAddresses} mailManagers={mailManagers} managerColors={managerColors} isCurrent={e.id===email.id} expanded={expanded.has(e.id)} menuOpen={menu?.emailId===e.id} labels={labels} mailLabels={e.id===email.id?mailLabels:(allMailLabels[e.id]??EMPTY_LABELS)} folders={folders} showQuote={showQuotes.has(e.id)} showSignature={showSignatures.has(e.id)} showOriginal={showOriginals.has(e.id)} onToggle={toggleMessage} onOpenMenu={openMenu} onToggleQuote={toggleQuoteFor} onToggleSignature={toggleSignatureFor} onLoad={onLoad} onExportRemote={onExportRemote} onStar={onStar} onUnread={onUnread} onRead={onRead} onUrgent={onUrgent} onMove={onMove} onReply={onReply} onToggleLabel={onToggleLabel} onOpenRules={onOpenRules}/>
      )}</div></div>
      {menu&&menuEmail&&<MessageMenu key={menuEmail.id} email={menuEmail} labels={labels} mailLabels={menuLabelsFor} folders={folders} isSpam={folders.some(f=>f.account===menuEmail.account&&f.name===menuEmail.remote?.folder&&f.attributes.some(a=>/junk/i.test(a)))} x={menu.x} y={menu.y} showOriginal={showOriginals.has(menuEmail.id)} showQuotes={showQuotes.has(menuEmail.id)} showSignature={showSignatures.has(menuEmail.id)} onClose={()=>setMenu(null)} onReply={onReply} onMove={onMove} onToggleLabel={onToggleLabel} onStar={onStar} onUrgent={onUrgent} onRead={onRead} onUnread={onUnread} onToggleOriginal={()=>toggleOriginal(menuEmail.id)} onToggleQuotes={()=>toggleReveal(menuEmail.id)} onOpenRules={onOpenRules}/>}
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

  const isCompact = compact;
  const bodyText = email.body || "";
  const segments = email.segments ?? (bodyText ? [{kind:"body" as const,text:bodyText}] : []);
  const mainSegments = segments.filter(segment => segment.kind === "body");
  const quoteSegments = segments.filter(segment => segment.kind === "quote");
  const signatureSegments = segments.filter(segment => segment.kind === "signature");
  const hasMainText = mainSegments.some(segment => segment.text.trim().length > 0);
  const hasAnyText = bodyText.trim().length > 0;
  const compactBodyPresent = Boolean(email.html) || hasAnyText || Boolean(email.bodyPending) || (showOriginal && bodyText.trim().length > 0);
  const htmlVisible = Boolean(email.html) && (showOriginal || !hasAnyText || !textMode);
  const renderAttachments = () => {
    if (!email.attachments?.length) return null;
    return <section className={isCompact ? `${compactBodyPresent ? "mt-3" : "mt-0"} border-t border-[var(--border)] ${compactBodyPresent ? "pt-3" : "pt-0"}` : "mt-3 mb-2"}>
      {!isCompact && <div className="mb-3 flex items-center justify-between gap-2"><h2 className="text-sm font-medium text-[var(--text)]">Вложения ({email.attachments.length})</h2><button type="button" aria-pressed={documentsOnly} onClick={()=>setDocumentsOnly(v=>!v)} className="rounded border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)]">{documentsOnly?"Вернуться к письму":"Документы"}</button></div>}
      {exportError && <p role="alert" className="mb-2 text-xs text-[var(--error)]">{exportError}</p>}
      <div className={`grid ${isCompact ? "gap-1.5" : "gap-2"}`}>
        {email.attachments.map(file => {
          const key=String(file.id ?? file.section);
          const busy=exporting===key;
          const {Icon,cls}=attachmentGlyph(file);
          return <div key={key} className="flex items-center gap-2 rounded-[var(--radius-md)] border border-[var(--border)] px-2 py-1.5 hover:bg-[var(--hover)]">
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--radius-sm)] bg-[var(--surface)]"><Icon size={17} className={cls}/></span>
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm text-[var(--text)]"><button type="button" className="max-w-full truncate text-left hover:underline disabled:opacity-50" disabled={exporting!==null || (file.id===null && !file.section)} title={file.filename} onClick={()=>void exportFile(file,true)}>{file.filename}</button><span className={`ml-2 text-xs ${exportErrorKey===key?"text-[var(--error)]":"text-[var(--muted)]"}`}>{busy?"Загрузка…":exportErrorKey===key?"Ошибка загрузки":file.stored?"Локально":"На сервере"}</span></p>
              <p className="truncate text-xs text-[var(--muted)]">{formatSize(file.size)}{!isCompact && ` · ${file.mime_type}`}</p>
            </div>
            <button type="button" title="Предварительный просмотр" aria-label="Предварительный просмотр" disabled={exporting!==null || (file.id===null && !file.section)} onClick={()=>void exportFile(file,true)} className={iconButton+" disabled:opacity-50"}>{busy?<LoaderCircle size={17} className="animate-spin"/>:<Eye size={17}/>}</button>
            <button type="button" title={file.stored?"Сохранить вложение":"Скачать с сервера"} aria-label="Сохранить вложение" disabled={exporting!==null || (file.id===null && !file.section)} onClick={()=>void exportFile(file)} className={iconButton+" disabled:opacity-50"}><Download size={17}/></button>
          </div>;
        })}
      </div>
    </section>;
  };

  if (isCompact) {
    const htmlSrcDoc = email.html ? htmlDocument : "";
    const renderCompactText = () => {
      if (showOriginal) return <div className="whitespace-pre-wrap">{bodyText || (email.bodyPending ? "Загрузка письма…" : "Текстовая версия отсутствует")}</div>;
      if (email.bodyPending && !hasMainText && !email.html) return <div className="text-sm text-[var(--muted)]">Загрузка письма…</div>;
      if (!hasMainText && !email.html && !bodyText) return null;
      return <>{mainSegments.filter(segment => segment.text.trim().length > 0).map((segment,index)=><div key={index} className="whitespace-pre-wrap">{segment.text.trim()}</div>)}</>;
    };
    return (
      <div className="min-w-0 px-3 py-2 text-[15px] leading-6 text-[var(--text)]">
        {compactBodyPresent && <>
          {email.html && htmlVisible ? (
            <iframe ref={htmlFrame} key={email.id} title="HTML письма" sandbox="allow-same-origin" referrerPolicy="no-referrer" scrolling="no" style={{height:htmlHeight}} className="block w-full rounded bg-transparent" srcDoc={htmlSrcDoc} />
          ) : (
            <div className="max-w-[720px] [overflow-wrap:anywhere]">
              {renderCompactText()}
            </div>
          )}
        </>}
        {renderAttachments()}
        {!showOriginal && (quoteSegments.length > 0 || signatureSegments.length > 0 || (email.html && hasAnyText) || !!email.attachments?.length) && <div className="mt-2">
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-[var(--muted)]">
            {quoteSegments.length > 0 && <button type="button" aria-expanded={quoteVisible} className="inline-flex items-center gap-1 hover:text-[var(--text)]" onClick={toggleQuote}>{quoteVisible?<ChevronUp size={12}/>:<ChevronDown size={12}/>}Цитата</button>}
            {signatureSegments.length > 0 && <button type="button" aria-expanded={signatureVisible} className="inline-flex items-center gap-1 hover:text-[var(--text)]" onClick={toggleSignature}>{signatureVisible?<ChevronUp size={12}/>:<ChevronDown size={12}/>}Подпись</button>}
            {(email.html && hasAnyText || !!email.attachments?.length) && <details className="relative ml-auto">
              <summary className="cursor-pointer list-none rounded px-2 py-0.5 hover:bg-[var(--hover)]" aria-label="Дополнительные параметры отображения"><MoreHorizontal size={16}/></summary>
              <div className="absolute right-0 bottom-full z-20 mb-1 w-40 rounded-md border border-[var(--border)] bg-[var(--list)] p-1 shadow-[var(--elevation)]">
                {email.html && hasAnyText && <button type="button" className={menuItemClass} onClick={event=>{event.currentTarget.closest("details")?.removeAttribute("open");setTextMode(v=>!v);}}>{htmlVisible?"Текстовая версия":"HTML-версия"}</button>}
                {!!email.attachments?.length && <button type="button" className={menuItemClass} onClick={event=>{event.currentTarget.closest("details")?.removeAttribute("open");setDocumentsOnly(true);}}>Документы</button>}
              </div>
            </details>}
          </div>
          {quoteVisible && quoteSegments.length > 0 && <div className="mt-1 whitespace-pre-wrap border-l border-[var(--border)] pl-3 text-[var(--muted)]">{quoteSegments.map(segment=>segment.text).join("\n")}</div>}
          {signatureVisible && signatureSegments.length > 0 && <div className="mt-1 whitespace-pre-wrap border-l border-[var(--border)] pl-3 text-[var(--muted)]">{signatureSegments.map(segment=>segment.text).join("\n")}</div>}
        </div>}
      </div>
    );
  }

  return (
    <section className={`flex ${compact?"":"h-full"} min-w-0 flex-col bg-[var(--background)]`}>
      {/* Панель действий */}
      <header className={`flex ${compact?"min-h-10":"min-h-11"} shrink-0 flex-wrap items-center gap-0.5 border-b border-[var(--border)] px-2 py-1`}>
        {onMode&&<div role="group" aria-label="Режим просмотра" className="mr-1 flex shrink-0 items-center rounded-md border border-[var(--border)] p-0.5 text-xs">
          <button type="button" aria-pressed={true} className="rounded bg-[var(--selected)] px-2 py-1 text-[var(--text)]" onClick={()=>onMode("mail")}>Письмо</button>
          <button type="button" aria-pressed={false} className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>onMode("dialog")}>Переписка</button>
        </div>}
        <button title="Ответить (R)" aria-label="Ответить" className={iconButton} onClick={() => onReply(email, "reply")}><Reply size={17}/></button>
        <button title="Ответить всем (A)" aria-label="Ответить всем" className={iconButton} onClick={() => onReply(email, "all")}><ReplyAll size={17}/></button>
        <button title="Переслать (F)" aria-label="Переслать" className={iconButton} onClick={() => onReply(email, "forward")}><Forward size={17}/></button>
        {aiEnabled&&<button title="AI-анализ письма" aria-label="AI-анализ письма" className={iconButton} disabled={aiAnalysis?.loading} onClick={()=>void runAiAnalysis()}><Sparkles size={17}/></button>}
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
        {onUrgent && <button title="Срочно" aria-label="Срочно" aria-pressed={mailLabels.some(isUrgentLabel)} className={`${iconButton} ${mailLabels.some(isUrgentLabel) ? "!text-[var(--error)]" : ""}`} onClick={() => onUrgent(email)}><AlertCircle size={17}/></button>}
        <div className="relative" data-mail-menu>
          <button title="Ещё действия" aria-label="Ещё действия" aria-expanded={moreOpen} className={iconButton} onClick={()=>{setMoreOpen(v=>!v);setMoveOpen(false);setLabelsOpen(false);}}><MoreHorizontal size={18}/></button>
          {moreOpen&&<div role="menu" className="absolute right-0 top-full z-30 mt-1 w-56 max-w-[calc(100vw-24px)] rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--list)] p-1 text-xs shadow-[var(--elevation)]">
            <button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);onUnread(email.id);}}>Отметить непрочитанным</button>
            <button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);onMove(email.id,isSpam?"inbox":"spam");}}>{isSpam?"Не спам — вернуть во входящие":"Отметить как спам"}</button>
            {!!email.attachments?.length&&<><div className="my-1 border-t border-[var(--border)]"/><button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);setDocumentsOnly(true);}}>Документы ({email.attachments.length})</button></>}
            {onOpenRules&&<><div className="my-1 border-t border-[var(--border)]"/><button role="menuitem" className="block w-full rounded px-2 py-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMoreOpen(false);onOpenRules();}}>Правила сортировки…</button></>}
          </div>}
        </div>
        <div className="flex-1" />
        {workspaceActions??(onContact&&<button title="Карточка клиента" aria-label="Карточка клиента" className={iconButton} onClick={onContact}><UserRound size={17}/></button>)}
        <button title="Закрыть письмо" aria-label="Закрыть письмо" onClick={onClose} className={iconButton}><X size={17}/></button>
      </header>

      {/* Содержимое */}
      <div className={compact?"min-w-0":"min-h-0 flex-1 overflow-y-auto overflow-x-hidden"}>
        <article className={compact?"min-w-0 px-4 py-2":"mx-auto max-w-[800px] px-6 py-5"}>
          {!compact && <>
          <h1 className="mb-1.5 [overflow-wrap:anywhere] text-base font-semibold leading-relaxed tracking-tight text-[var(--text)]">
            {email.subject}
          </h1>
          {aiAnalysis&&<div className="mb-3 rounded-md border border-[var(--border)] bg-[var(--surface)] p-3 text-xs" aria-label="AI-анализ письма">
            {aiAnalysis.loading&&<p role="status" className="text-[var(--muted)]">AI-анализ…</p>}
            {aiAnalysis.error&&<div role="alert"><p className="font-medium">Не удалось завершить AI-анализ</p><p className="mt-1 text-[var(--muted)]">{aiAnalysis.error}</p><div className="mt-2 flex gap-3"><button type="button" className="rounded border border-[var(--border)] px-2 py-1" onClick={()=>void runAiAnalysis(true)}>Повторить анализ</button><button type="button" className="text-[var(--muted)]" onClick={()=>setAiAnalysis(null)}>Скрыть</button></div></div>}
            {aiAnalysis.data&&<>
              <div className="mb-1 flex flex-wrap items-center gap-2"><span className="font-medium">AI-анализ</span><span className="text-[var(--muted)]">{String(aiAnalysis.data.provider??"")} · {String(aiAnalysis.data.model??"")}{aiAnalysis.data.cached?" · из кеша":""}{aiAnalysis.data.paidModelUsed?" · аналитическая модель":""}</span><button type="button" className="ml-auto rounded px-2 py-0.5 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>setAiAnalysis(null)}>Скрыть</button></div>
              <p className="mb-1 break-words">{String(aiAnalysis.data.summary??"")}</p>
              <p className="mb-1 text-[var(--muted)]">Потребность: {aiAnalysis.data.needDetected===true?"обнаружена":aiAnalysis.data.needDetected===false?"не обнаружена":"не определена"}{typeof aiAnalysis.data.needConfidence==="number"?` (${Math.round(aiAnalysis.data.needConfidence*100)}%)`:""}{aiAnalysis.data.needReason?` · ${String(aiAnalysis.data.needReason)}`:""}</p>
              {Array.isArray(aiAnalysis.data.keyPoints)&&(aiAnalysis.data.keyPoints as unknown[]).length>0&&<ul className="mb-1 list-disc pl-4 text-[var(--muted)]">{(aiAnalysis.data.keyPoints as unknown[]).slice(0,8).map((point,index)=><li key={index}>{String(point)}</li>)}</ul>}
              {!!aiAnalysis.data.suggestedAction&&<p className="mb-1">Следующий шаг: {String(aiAnalysis.data.suggestedAction)}</p>}
              <p className="text-[11px] text-[var(--muted)]">Требует проверки; письмо не отправляется автоматически.</p>
            </>}
          </div>}
          {(mailManagers[email.id]||mailLabels.some(l=>!isManagerLabel(l)))&&<div className="mb-2 flex flex-wrap gap-1">{mailManagers[email.id]&&<span className="rounded-full px-2 py-0.5 text-[11px] font-medium text-white" style={{background:managerAvatarColor(mailManagers[email.id],managerColors)}}>Ответственный: {mailManagers[email.id]}</span>}{mailLabels.filter(l=>!isManagerLabel(l)).map(l=><span key={l.id} className="rounded-full px-2 py-0.5 text-[11px] font-medium text-white" style={{background:l.color}}>{l.name}</span>)}</div>}

          <div className="border-b border-[var(--border)] pb-3">
            <button type="button" aria-expanded={detailsOpen} onClick={()=>setDetailsOpen(v=>!v)} className="flex w-full items-center gap-2.5 rounded text-left hover:bg-[var(--hover)]">
              <span title="Карточка клиента" className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white" style={{ backgroundColor: managerAvatarColor(mailManagers[email.id],managerColors) }}>{email.avatar}</span>
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium text-[var(--text)]">{email.sender}</span>
                <span className="block truncate text-xs text-[var(--muted)]">{email.address}</span>
              </span>
              <span className="shrink-0 text-xs text-[var(--muted)]">{email.date}</span>
              {detailsOpen?<ChevronUp size={14} className="shrink-0 text-[var(--muted)]"/>:<ChevronDown size={14} className="shrink-0 text-[var(--muted)]"/>}
            </button>
            <p className="mt-1 truncate pl-[46px] text-[11px] text-[var(--muted)]" title={[email.account,folderDisplayName(email.localFolder??email.remote?.folder??email.folder)].filter(Boolean).join(" · ")}>{[email.account,folderDisplayName(email.localFolder??email.remote?.folder??email.folder)].filter(Boolean).join(" · ")}</p>
             {detailsOpen&&<dl className="mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 rounded-[var(--radius-sm)] bg-[var(--list)] p-2 text-xs">
              <dt className="text-[var(--muted)]">От</dt><dd className="break-all text-[var(--text)]">{email.sender} &lt;{email.address}&gt;</dd>
              {email.to&&email.to.length>0&&<><dt className="text-[var(--muted)]">Кому</dt><dd className="break-all text-[var(--text)]">{email.to.join(", ")}</dd></>}
              {email.cc&&email.cc.length>0&&<><dt className="text-[var(--muted)]">Копия</dt><dd className="break-all text-[var(--text)]">{email.cc.join(", ")}</dd></>}
              <dt className="text-[var(--muted)]">Дата</dt><dd className="text-[var(--text)]">{email.date}</dd>
              <dt className="text-[var(--muted)]">Папка</dt><dd className="text-[var(--text)]">{folderDisplayName(email.localFolder??email.remote?.folder??email.folder)}</dd>
            </dl>}
          </div>
          </>}
          {email.attachmentError && <p className="mb-4 text-sm text-[var(--warning)]">Не удалось обработать вложения. Откройте письмо повторно.</p>}
          {renderAttachments()}
          <div className={`max-w-[720px] [overflow-wrap:anywhere] ${compact?"py-1 leading-6":"py-5 whitespace-pre-wrap"} text-[15px] leading-7 text-[var(--text)]`}>
            {email.html && <button className="mb-3 block text-xs text-[var(--accent)]" onClick={() => setTextMode(v => !v)}>{textMode ? "HTML" : "Текст"}</button>}
            {email.html && (!textMode || !email.body.trim()) ? <><iframe ref={htmlFrame} key={email.id} title="HTML письма" sandbox="allow-same-origin" referrerPolicy="no-referrer" scrolling="no" style={{height:htmlHeight}} className="block w-full rounded bg-[var(--background)]" srcDoc={mailHtmlDocument} /></> : (()=>{const body=email.body||(email.bodyPending?"Загрузка письма…":"Текстовая версия отсутствует");return <div className="whitespace-pre-wrap">{body}</div>;})()}
          </div>

          </article>
      </div>
    </section>
  );
}

export default EmailView;
