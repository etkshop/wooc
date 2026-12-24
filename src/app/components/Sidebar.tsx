"use client";

import { invoke } from "@tauri-apps/api/core";
import { folderDisplayName, folderName } from "./folderNames";
import { useState, useEffect } from "react";
import {
  Users,
  Folder as FolderIcon,
  Plus,
  Star,
  Inbox,
  Settings,
  SquarePen,
  Mail,
  PanelLeftOpen,
  FolderPlus,
  Tag,
  Pencil,
  ChevronRight,
  ChevronDown,
  Send,
  FilePenLine,
  Activity,
  ClipboardCheck,
  RefreshCw,
  Search,
  X,
  AlertCircle,
} from "lucide-react";
import type { Label } from "./workspaceTypes";
import { isUrgentLabel } from "./workspaceTypes";
import { useDialogs } from "./Dialogs";

export type Folder =
  | `mailbox:${string}`
  | "all-inbox"
  | `account:${string}`
  | "inbox"
  | "sent"
  | "local-sent"
  | "urgent"
  | "drafts"
  | "archive"
  | "trash"
  | "spam"
  | `imap:${string}`;

export interface RemoteFolder { account?: string; name: string; delimiter: string | null; attributes: string[] }

export type MailStatusState =
  | "unknown"
  | "connecting"
  | "syncing"
  | "synced"
  | "local"
  | "sending"
  | "attention";

export interface MailStatus {
  state: MailStatusState;
  label: string;
  detail?: string;
}

interface SidebarProps {
  activeFolder: Folder;
  onDropEmail: (id:number,folder:Folder)=>void;
  onFolderChange: (folder: Folder) => void;
  onSettings: () => void;
  onCompose: () => void;
  account: string;
  connected: boolean;
  unreadCount: number;
  folderCounts:Record<string,number>;
  remoteFolders?: RemoteFolder[];
  accounts?: string[];
  collapsed?: boolean;
  onAddAccount?: () => void;
  onExpandWorkspace?: () => void;
  labels?: Label[];
  activeLabelId?: number | null;
  onLabelSelect?: (label: Label | null) => void;
  onCreateLabel?: (name: string, color: string) => Promise<Label | void>;
  onUpdateLabel?: (label: Label) => Promise<void>;
  onCreateFolder?: (account: string, parent: string, name: string, delimiter: string) => Promise<void>;
  onRenameFolder?: (account: string, oldName: string, newName: string, delimiter: string) => Promise<void>;
  mailStatus?: MailStatus;
  onOpenJournal?: () => void;
  onOpenDiagnostics?: () => void;
  onOpenCrm?: (target?: { tab: "orgs" | "contacts"; id?: number }) => void;
  crmOpen?: boolean;
  onOpenAnalytics?: () => void;
  analyticsOpen?: boolean;
  onOpenControl?: () => void;
  controlOpen?: boolean;
  taskSummary?: {open:number;overdue:number;reminders:number}|null;
  onOpenTasks?: (status:string)=>void;
  urgentCount?: number;
  urgentLabel?: Label | null;
}

const statusDot: Record<MailStatusState, string> = {
  unknown: "bg-[var(--muted)]",
  connecting: "bg-[var(--warning)]",
  syncing: "bg-[var(--accent)]",
  synced: "bg-[var(--success)]",
  local: "bg-[var(--muted)]",
  sending: "bg-[var(--accent)]",
  attention: "bg-[var(--error)]",
};

export default function Sidebar({
  activeFolder,
  onDropEmail,
  onFolderChange,
  onSettings,
  onCompose,
  account,
  connected,
  unreadCount,folderCounts,
  remoteFolders = [],
  accounts = [], collapsed = false, onExpandWorkspace,
  labels = [], activeLabelId = null, onLabelSelect, onCreateLabel, onUpdateLabel, onCreateFolder, onRenameFolder,
  mailStatus, onOpenJournal, onOpenDiagnostics, onOpenCrm, crmOpen = false,
  onOpenAnalytics, analyticsOpen = false,
  onOpenControl, controlOpen = false, taskSummary, onOpenTasks,
  urgentCount = 0, urgentLabel = null,
}: SidebarProps) {
  const dialogs = useDialogs();
  const scope = "all-accounts-v2";
  async function restore(key:string,fallback:string){
    const raw=await invoke<string|null>("load_setting",{key});
    if(raw!==null)return JSON.parse(raw);
    const legacy=localStorage.getItem(key);
    if(legacy!==null){const value=JSON.parse(legacy);await invoke("save_setting",{key,payload:legacy});localStorage.removeItem(key);return value;}
    return JSON.parse(fallback);
  }
  function persist(key:string,value:unknown){void invoke("save_setting",{key,payload:JSON.stringify(value)}).catch(e=>void dialogs.alert({title:"Не удалось сохранить настройки",message:String(e),tone:"error"}));}
  const [favorites, setFavorites] = useState<string[]>([]);
  useEffect(() => {
    void restore("imap-favorites:"+scope,"[]").then(saved=>setFavorites(Array.isArray(saved)?saved.filter(v=>typeof v==="string"):[])).catch(console.error);
  }, [scope]);
  function toggleFavorite(name: string) {
    const next = favorites.includes(name) ? favorites.filter(f => f !== name) : [...favorites, name];
    setFavorites(next);
    persist("imap-favorites:"+scope,next);
  }
  const toggle = toggleFavorite;
  type Group = { id: string; name: string; folders: string[]; collapsed: boolean };
  type Layout = { groups: Group[]; order: string[]; hidden: string[]; aliases: Record<string,string> };
  const empty = (): Layout => ({groups:[],order:[],hidden:[],aliases:{}});
  const [layout,setLayout] = useState<Layout>(empty);
  const [menu,setMenu] = useState<string|null>(null);
  const [drag,setDrag] = useState<string|null>(null);
  const [dragOver,setDragOver] = useState<string|null>(null);
  const [groupOver,setGroupOver] = useState<string|null>(null);
  const [favOver,setFavOver] = useState(false);
  const [dragOpen,setDragOpen] = useState<Record<string,boolean>>({});
  const [groupDrag,setGroupDrag] = useState<string|null>(null);
  const [query,setQuery] = useState("");
  const [searchOpen,setSearchOpen] = useState(false);
  const [allFoldersOpen,setAllFoldersOpen] = useState(false);
  const [labelsOpen,setLabelsOpen] = useState(false);
  const [statusOpen,setStatusOpen] = useState(false);
  useEffect(()=>{
    void restore("sidebar-all-folders-open","false").then(v=>setAllFoldersOpen(v===true)).catch(console.error);
    void restore("sidebar-labels-open","false").then(v=>setLabelsOpen(v===true)).catch(console.error);
  },[]);
  function toggleAllFolders(){
    const next=!allFoldersOpen;setAllFoldersOpen(next);persist("sidebar-all-folders-open",next);
  }
  function toggleLabels(){
    const next=!labelsOpen;setLabelsOpen(next);persist("sidebar-labels-open",next);
  }
  useEffect(() => {
    setMenu(null);
    let active=true;
    void invoke<string|null>("load_layout",{account:scope}).then(async raw=>{const legacy=localStorage.getItem("imap-layout:"+scope);const value=raw??legacy;if(value&&active)setLayout({...empty(),...JSON.parse(value)});if(!raw&&legacy)await invoke("save_layout",{account:scope,payload:legacy});if(legacy)localStorage.removeItem("imap-layout:"+scope);}).catch(console.error);
    return ()=>{active=false;};
  },[scope]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {if ((e.ctrlKey || e.metaKey) && e.code==="KeyK") {e.preventDefault();setSearchOpen(true);window.requestAnimationFrame(()=>document.getElementById("folder-search")?.focus());}};
    window.addEventListener("keydown",key);return ()=>window.removeEventListener("keydown",key);
  },[]);
  const closeSearch=()=>{setSearchOpen(false);setQuery("");};
  function save(next: Layout) {setLayout(next);void invoke("save_layout",{account:scope,payload:JSON.stringify(next)}).catch(console.error);}
  async function addGroup() {
    const name=(await dialogs.promptText({title:"Новая группа папок",label:"Название группы",placeholder:"Например, Работа",confirmLabel:"Создать"})??"").trim();
    if(name)save({...layout,groups:[...layout.groups,{id:crypto.randomUUID(),name,folders:[],collapsed:false}]});
  }
  function addTo(id:string,name:string) {save({...layout,groups:layout.groups.map(g=>g.id===id?{...g,folders:[...new Set([...g.folders,name])]}:g)});}
  function move(name:string,target:string,group?:string) {
    if(name===target)return;
    const reorder=(items:string[])=>{const next=items.filter(x=>x!==name);const i=next.indexOf(target);next.splice(i<0?next.length:i,0,name);return next;};
    if(group)save({...layout,groups:layout.groups.map(g=>g.id===group?{...g,folders:reorder(g.folders)}:g)});
    else save({...layout,order:reorder([...new Set([...layout.order,...remoteFolders.map(f=>JSON.stringify([f.account||account,f.name]))])])});
  }
  const keyOf=(f:RemoteFolder)=>JSON.stringify([f.account||account,f.name]);
  const label=(f:RemoteFolder)=>layout.aliases[keyOf(f)]||folderDisplayName(f.name,f.attributes,f.delimiter);
  const searchLabel=(f:RemoteFolder)=>{
    const parts=f.delimiter?f.name.split(f.delimiter):[f.name];
    if(parts.length<2)return label(f);
    return [...parts.slice(0,-1).map((part,i)=>i===0&&part.toUpperCase()==="INBOX"?"Входящие":folderDisplayName(part)),label(f)].join(" / ");
  };
  const byName=new Map(remoteFolders.map(f=>[keyOf(f),f]));
  const ordered=[...remoteFolders].sort((a,b)=>(layout.order.indexOf(keyOf(a))<0?Infinity:layout.order.indexOf(keyOf(a)))-(layout.order.indexOf(keyOf(b))<0?Infinity:layout.order.indexOf(keyOf(b))));
  type TreeNode={label:string;folder?:RemoteFolder;children:Map<string,TreeNode>};
  function rootFor(login:string){
    const root:TreeNode={label:"",children:new Map()};
    for(const f of ordered){
      if(f.account!==login||layout.hidden.includes(keyOf(f)))continue;
      let node=root;
      const parts=f.delimiter?f.name.split(f.delimiter):[f.name];
      for(const part of parts){if(!node.children.has(part))node.children.set(part,{label:folderDisplayName(part),children:new Map()});node=node.children.get(part)!;}
      node.folder=f;
    }
    return root;
  }
  function row(f:RemoteFolder,title=label(f),group?:string,allowActive=true){
    const key=keyOf(f);
    const isForbiddenTarget=(item:RemoteFolder)=>item.attributes.some(a=>/trash|archive|noselect/i.test(a))||/(^|[/.])(trash|deleted|deleted items|archive|archives|корзина|удаленные|удалённые|архив)$/i.test(folderName(item.name));
    const forbidden=isForbiddenTarget(f);
    const active=allowActive&&activeFolder===`mailbox:${key}`;
    const endDrag=()=>{setDrag(null);setDragOver(null);setGroupOver(null);setFavOver(false);setDragOpen({});document.body.classList.remove("barabachka-dragging");};
    return <div key={key} data-mail-drop-target={!forbidden ? `mailbox:${key}` : undefined} className={`relative min-w-0 rounded-[var(--radius-sm)] ${dragOver===key?"drop-target-active":""}`} draggable onDragStart={e=>{e.stopPropagation();setDrag(key);document.body.classList.add("barabachka-dragging");e.dataTransfer.setData("text/plain",key);}} onDragEnd={endDrag} onDragOver={e=>{if((e.dataTransfer.types.includes("application/x-barabachka-email")||(!drag&&!groupDrag&&e.dataTransfer.types.includes("text/plain")))){if(forbidden)return;e.preventDefault();e.dataTransfer.dropEffect="move";setDragOver(old=>old===key?old:key);}else e.preventDefault();}} onDragLeave={e=>{if(!e.currentTarget.contains(e.relatedTarget as Node))setDragOver(old=>old===key?null:old);}} onDrop={e=>{e.preventDefault();e.stopPropagation();const plain=e.dataTransfer.getData("text/plain");const mail=e.dataTransfer.getData("application/x-barabachka-email")||(plain.startsWith("barabachka-email:")?plain.slice("barabachka-email:".length):"");if(mail){if(!forbidden && /^\d+$/.test(mail))onDropEmail(Number(mail),`mailbox:${key}`);setDragOver(null);setDrag(null);document.body.classList.remove("barabachka-dragging");return;}if(drag){if(group==="__favorites"){const next=favorites.filter(n=>n!==drag);next.splice(Math.max(0,next.indexOf(key)),0,drag);setFavorites(next);persist("imap-favorites:"+scope,next);}else move(drag,key,group);}endDrag();}}>
      <div className="group relative flex items-center gap-1">
        <button disabled={f.attributes.some(a=>/noselect/i.test(a))} title={(f.account||account)+" · "+folderName(f.name)} data-mail-folder={key} onClick={()=>onFolderChange(`mailbox:${key}`)} onContextMenu={e=>{e.preventDefault();setMenu(menu===key?null:key);}} aria-current={active?"page":undefined} className={`flex h-[var(--folder-row)] min-w-0 flex-1 items-center gap-2 rounded-[var(--radius-sm)] px-2 text-left text-[13px] ${active?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--text-secondary)] hover:bg-[var(--hover)]"}`}><FolderIcon size={15} className="shrink-0 opacity-70"/><span className="min-w-0 flex-1 truncate">{title}</span>{folderCounts[key]>0&&<span className="shrink-0 rounded-full bg-[var(--accent-soft)] px-1.5 text-[11px] font-medium text-[var(--accent)] tabular-nums">{folderCounts[key]}</span>}</button>
        <button title={favorites.includes(key)?"Убрать из избранного":"В избранное"} aria-label={favorites.includes(key)?"Убрать из избранного":"В избранное"} aria-pressed={favorites.includes(key)} onClick={()=>toggle(key)} className={`${favorites.includes(key)?"":"opacity-0 pointer-events-none group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto"} flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--muted)] hover:text-[var(--text)]`}><Star size={13} fill={favorites.includes(key)?"currentColor":"none"}/></button>
        <button title="Действия с папкой" aria-label={"Действия с папкой "+title} aria-expanded={menu===key} onClick={()=>setMenu(menu===key?null:key)} className="flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--muted)] hover:text-[var(--text)] opacity-0 pointer-events-none group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto">⋯</button>
      </div>
      {menu===key&&<div role="menu" className="mt-0.5 rounded-[var(--radius-sm)] border border-[var(--border)] bg-[var(--surface)] p-1 text-xs shadow-[var(--elevation-sm)]">
        {layout.groups.map(g=><button role="menuitem" key={g.id} className="block w-full rounded p-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{addTo(g.id,key);setMenu(null);}}>В группу: {g.name}</button>)}
        <button role="menuitem" className="block w-full rounded p-1.5 text-left hover:bg-[var(--hover)]" onClick={async()=>{const name=await dialogs.promptText({title:"Отображаемое имя папки",label:"Имя в интерфейсе",initialValue:label(f),confirmLabel:"Сохранить"});if(name!==null)save({...layout,aliases:{...layout.aliases,[key]:name.trim()}});setMenu(null);}}>Переименовать в интерфейсе</button>
        <button role="menuitem" className="block w-full rounded p-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{save({...layout,hidden:layout.hidden.includes(key)?layout.hidden.filter(n=>n!==key):[...layout.hidden,key]});setMenu(null);}}>{layout.hidden.includes(key)?"Показать в дереве":"Скрыть из дерева"}</button>
        {group&&group!=="__favorites"&&<button role="menuitem" className="block w-full rounded p-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{save({...layout,groups:layout.groups.map(g=>g.id===group?{...g,folders:g.folders.filter(n=>n!==key)}:g)});setMenu(null);}}>Убрать из группы</button>}
        {onCreateFolder&&!isSystemFolder(f)&&<button role="menuitem" className="block w-full rounded p-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMenu(null);void createFolderFor(f.account||account,f.name,f.delimiter||"/");}}>Создать вложенную папку…</button>}
        {onRenameFolder&&!isSystemFolder(f)&&<button role="menuitem" className="block w-full rounded p-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{setMenu(null);void renameFolderFor(f);}}>Переименовать / переместить на сервере…</button>}
        {favorites.includes(key)&&<button role="menuitem" className="block w-full rounded p-1.5 text-left hover:bg-[var(--hover)]" onClick={()=>{toggle(key);setMenu(null);}}>Убрать из избранного</button>}
      </div>}
    </div>;
  }
  const [expanded,setExpanded]=useState<Record<string,boolean>>({});
  useEffect(()=>{void restore("expanded-folders","{}").then(setExpanded).catch(console.error);},[]);
  function toggleExpanded(key:string,open:boolean){const next={...expanded,[key]:!open};setExpanded(next);persist("expanded-folders",next);}
  function tree(node:TreeNode,key:string):React.ReactNode{
    if(!node.children.size)return node.folder?row(node.folder,undefined,undefined,!favorites.includes(keyOf(node.folder))):null;
    const open=expanded[key]??false;
    const reveal=open||!!dragOpen[key];
    const hasChildren=node.children.size>0;
    return <div key={key} onDragOver={e=>{if(hasChildren&&(drag||e.dataTransfer.types.includes("application/x-barabachka-email"))){e.preventDefault();setDragOpen(old=>old[key]?old:{...old,[key]:true});}}} onDragLeave={e=>{if(!e.currentTarget.contains(e.relatedTarget as Node))setDragOpen(old=>{if(!old[key])return old;const next={...old};delete next[key];return next;});}}><div className="flex items-center"><button className="w-5 shrink-0 text-xs text-[var(--muted)]" aria-label={open?"Свернуть":"Развернуть"} aria-expanded={open} onClick={()=>toggleExpanded(key,open)}>{open?<ChevronDown size={12}/>:<ChevronRight size={12}/>}</button><div className="min-w-0 flex-1">{node.folder?row(node.folder,undefined,undefined,!favorites.includes(keyOf(node.folder))):<button className="truncate text-xs" onClick={()=>toggleExpanded(key,open)}>{node.label}</button>}</div></div>{reveal&&<div className="section-reveal pl-3">{Array.from(node.children.entries()).map(([k,v])=>tree(v,key+"/"+k))}</div>}</div>;
  }
  const [newLabelOpen,setNewLabelOpen]=useState(false);
  const [newLabelName,setNewLabelName]=useState("");
  const [newLabelColor,setNewLabelColor]=useState("#5271ff");
  const [folderBusy,setFolderBusy]=useState(false);
  const [folderError,setFolderError]=useState("");
  async function createFolderFor(accountLogin:string, parent:string, delimiter:string){
    if(!onCreateFolder||folderBusy)return;
    const name=(await dialogs.promptText({title:parent?"Новая вложенная папка":"Новая папка",label:parent?"Название вложенной папки в «"+folderName(parent)+"»":"Название новой папки",confirmLabel:"Создать"})??"").trim();
    if(!name)return;
    setFolderBusy(true);setFolderError("");
    try{await onCreateFolder(accountLogin,parent,name,delimiter);}catch(e){setFolderError(String(e));await dialogs.alert({title:"Не удалось создать папку",message:String(e),tone:"error"});}finally{setFolderBusy(false);}
  }
  async function renameFolderFor(f:RemoteFolder){
    if(!onRenameFolder||folderBusy)return;
    const delimiter=f.delimiter||"/";
    const current=f.name;
    const leaf=current.split(delimiter).at(-1)||current;
    const next=(await dialogs.promptText({title:"Переименовать или переместить папку",label:"Новое имя (можно указать путь с разделителем)",initialValue:leaf,confirmLabel:"Далее"})??"").trim();
    if(!next||next===leaf)return;
    const parent=current.includes(delimiter)?current.slice(0,current.lastIndexOf(delimiter)+1):"";
    const full=parent+next;
    if(!await dialogs.confirm({title:"Переименовать папку на сервере?",message:"Папка «"+folderName(current)+"» будет переименована или перемещена. Связи писем, меток и документов сохранятся.",confirmLabel:"Переименовать"}))return;
    setFolderBusy(true);setFolderError("");
    try{await onRenameFolder(f.account||account,current,full,delimiter);}catch(e){setFolderError(String(e));await dialogs.alert({title:"Не удалось изменить папку",message:String(e),tone:"error"});}finally{setFolderBusy(false);}
  }
  function isSystemFolder(f:RemoteFolder){
    if(f.name.toUpperCase()==="INBOX")return true;
    return f.attributes.some(a=>/^(\\|\\)?(inbox|sent|drafts|trash|junk|archive|all|flagged)$/i.test(a)||/noselect/i.test(a));
  }
  async function editLabel(l:Label){
    const name=(await dialogs.promptText({title:"Название метки",label:"Название",initialValue:l.name,confirmLabel:"Далее"})??"").trim();
    if(!name)return;
    const color=(await dialogs.promptText({title:"Цвет метки",label:"HEX-цвет",initialValue:l.color,placeholder:"#5271ff",confirmLabel:"Сохранить",validate:value=>/^#[0-9a-fA-F]{6}$/.test(value.trim())?null:"Укажите цвет в формате #RRGGBB"})??"").trim();
    if(!color)return;
    try{await onUpdateLabel?.({...l,name,color});}catch(e){await dialogs.alert({title:"Не удалось изменить метку",message:String(e),tone:"error"});}
  }

  if(collapsed)return <aside aria-label="Быстрая навигация" className="mail-navigation flex h-full flex-col items-center gap-2 bg-[var(--sidebar)] py-3">
    <button title="Показать папки и письма" aria-label="Показать папки и письма" onClick={onExpandWorkspace} className="rounded-lg p-2 hover:bg-[var(--hover)]"><PanelLeftOpen size={20}/></button>
    <button title="Написать" aria-label="Написать" onClick={onCompose} disabled={!connected} className="rounded-lg p-2 hover:bg-[var(--hover)] disabled:opacity-40"><SquarePen size={20}/></button>
    {onOpenCrm&&<button title="CRM" aria-label="Открыть CRM" aria-current={crmOpen?"page":undefined} onClick={()=>onOpenCrm()} className={`rounded-lg p-2 ${crmOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Users size={19}/></button>}
    {onOpenAnalytics&&<button title="Аналитика" aria-label="Открыть аналитику" aria-current={analyticsOpen?"page":undefined} onClick={()=>onOpenAnalytics()} className={`rounded-lg p-2 ${analyticsOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Activity size={19}/></button>}
    {onOpenControl&&<button title="Контроль" aria-label="Открыть контроль" aria-current={controlOpen?"page":undefined} onClick={()=>onOpenControl()} className={`rounded-lg p-2 ${controlOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><ClipboardCheck size={19}/></button>}
    {onOpenTasks&&taskSummary&&<button type="button" title={`Задачи: ${taskSummary.open} в работе, ${taskSummary.overdue} просрочено, ${taskSummary.reminders} напоминаний`} aria-label={`Задачи: ${taskSummary.open} в работе, ${taskSummary.overdue} просрочено, ${taskSummary.reminders} напоминаний`} onClick={()=>onOpenTasks(taskSummary.reminders>0?"reminders":taskSummary.overdue>0?"overdue":"open")} className={`relative rounded-lg p-2 hover:bg-[var(--hover)] ${taskSummary.overdue>0?"text-[var(--danger)]":"text-[var(--muted)]"}`}><ClipboardCheck size={19}/>{taskSummary.open>0&&<span className="absolute -right-0.5 -top-0.5 min-w-4 rounded-full bg-[var(--accent)] px-0.5 text-center text-[10px] leading-4 text-white">{taskSummary.open>99?"99+":taskSummary.open}</span>}{(taskSummary.reminders>0||taskSummary.overdue>0)&&<span className="absolute bottom-0.5 left-0.5 h-2 w-2 rounded-full bg-red-500" aria-hidden="true"/>}</button>}
    <button title="Все входящие" aria-label="Все входящие" onClick={()=>onFolderChange("all-inbox")} className="relative rounded-lg p-2 hover:bg-[var(--hover)]"><Inbox size={20}/>{unreadCount>0&&<span className="absolute right-0 top-0 h-2 w-2 rounded-full bg-[var(--accent)]"/>}</button>
    <button title="Настройки" aria-label="Настройки" onClick={onSettings} className="mt-auto rounded-lg p-2 hover:bg-[var(--hover)]"><Settings size={20}/></button>
  </aside>;
  return (
    <aside className="mail-navigation flex h-full min-w-0 bg-[var(--sidebar)]">
      <div className="flex w-11 shrink-0 flex-col items-center gap-2 border-r border-[var(--border)] py-3">
        <button title="Почта" aria-label="Почта" aria-current={!crmOpen&&!analyticsOpen&&!controlOpen?"page":undefined} onClick={()=>onFolderChange("all-inbox")} className={`rounded-lg p-2 ${!crmOpen&&!analyticsOpen&&!controlOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Mail size={19}/></button>
        {onOpenCrm&&<button title="Организации и контакты" aria-label="Организации и контакты" aria-current={crmOpen?"page":undefined} onClick={()=>onOpenCrm({tab:"orgs"})} className={`rounded-lg p-2 ${crmOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Users size={19}/></button>}
        {onOpenAnalytics&&<button title="Аналитика" aria-label="Аналитика" aria-current={analyticsOpen?"page":undefined} onClick={()=>onOpenAnalytics()} className={`rounded-lg p-2 ${analyticsOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Activity size={19}/></button>}
        {onOpenControl&&<button title="Контроль" aria-label="Контроль" aria-current={controlOpen?"page":undefined} onClick={()=>onOpenControl()} className={`rounded-lg p-2 ${controlOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><ClipboardCheck size={19}/></button>}
    {onOpenTasks&&taskSummary&&<button type="button" title={`Задачи: ${taskSummary.open} в работе, ${taskSummary.overdue} просрочено, ${taskSummary.reminders} напоминаний`} aria-label={`Задачи: ${taskSummary.open} в работе, ${taskSummary.overdue} просрочено, ${taskSummary.reminders} напоминаний`} onClick={()=>onOpenTasks(taskSummary.reminders>0?"reminders":taskSummary.overdue>0?"overdue":"open")} className={`relative rounded-lg p-2 hover:bg-[var(--hover)] ${taskSummary.overdue>0?"text-[var(--danger)]":"text-[var(--muted)]"}`}><ClipboardCheck size={19}/>{taskSummary.open>0&&<span className="absolute -right-0.5 -top-0.5 min-w-4 rounded-full bg-[var(--accent)] px-0.5 text-center text-[10px] leading-4 text-white">{taskSummary.open>99?"99+":taskSummary.open}</span>}{(taskSummary.reminders>0||taskSummary.overdue>0)&&<span className="absolute bottom-0.5 left-0.5 h-2 w-2 rounded-full bg-red-500" aria-hidden="true"/>}</button>}
        <button title="Настройки" aria-label="Настройки" onClick={onSettings} className="mt-auto rounded-lg p-2 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><Settings size={19}/></button>
      </div>
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="flex h-11 shrink-0 items-center gap-1 px-3">
          <span className="text-sm font-semibold">Почта</span>
          <span className="min-w-0 flex-1 truncate text-right text-[10px] text-[var(--muted)]" title={account}>{account}</span>
          <button type="button" title="Поиск папки (Cmd/Ctrl+K)" aria-label="Поиск папки" aria-expanded={searchOpen} onClick={()=>{if(searchOpen)closeSearch();else{setSearchOpen(true);window.requestAnimationFrame(()=>document.getElementById("folder-search")?.focus());}}} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><Search size={15}/></button>
        </div>
        {searchOpen&&<div className="px-3 pb-2">
          <label className="sr-only" htmlFor="folder-search">Поиск папки</label>
          <input id="folder-search" value={query} autoFocus onChange={e=>setQuery(e.target.value)} onKeyDown={e=>{if(e.key==="Escape"){e.preventDefault();e.stopPropagation();closeSearch();}}} placeholder="Найти папку" className="h-7 w-full rounded-[var(--radius-sm)] border border-[var(--border)] bg-[var(--input)] px-2 text-xs text-[var(--text)] placeholder:text-[var(--muted)]"/>
        </div>}
        <div className="px-3 pb-2">
          <button
            onClick={onCompose}
            disabled={!connected}
            className="flex h-8 w-full items-center justify-center gap-2 rounded-[var(--radius-md)] bg-[var(--accent)] px-3 text-[13px] font-medium text-[var(--on-accent)] hover:bg-[var(--accent-hover)] disabled:opacity-40"
          >
            <SquarePen size={15} />
            <span className="truncate">Написать</span>
          </button>
        </div>

        <nav aria-label="Папки и метки" className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {query.trim() ? (
            <div className="mt-1">
              <div className="px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]">Найденные папки</div>
              {remoteFolders.filter(f=>label(f).toLowerCase().includes(query.toLowerCase())||folderDisplayName(f.name,f.attributes,f.delimiter).toLowerCase().includes(query.toLowerCase())).map(f=>row(f,searchLabel(f)))}
              {remoteFolders.filter(f=>label(f).toLowerCase().includes(query.toLowerCase())||folderDisplayName(f.name,f.attributes,f.delimiter).toLowerCase().includes(query.toLowerCase())).length===0&&<p className="px-2 py-2 text-xs text-[var(--muted)]">Папки не найдены</p>}
            </div>
          ) : (
            <>
              <section className="mb-2">
                <div className="px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]">Рабочие папки</div>
                <div className="pr-14"><button aria-current={activeFolder==="all-inbox"?"page":undefined} className={`flex h-[var(--folder-row)] w-full items-center gap-2 rounded-[var(--radius-sm)] px-2 text-left text-[13px] ${activeFolder==="all-inbox"?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--text-secondary)] hover:bg-[var(--hover)]"}`} onClick={()=>onFolderChange("all-inbox")}>
                  <Inbox size={15}/><span className="min-w-0 flex-1 truncate">Все входящие</span>{unreadCount>0&&<span className="rounded-full bg-[var(--accent-soft)] px-1.5 text-[11px] font-medium text-[var(--accent)] tabular-nums">{unreadCount}</span>}
                </button></div>
                {urgentLabel && urgentCount > 0 && <div className="pr-14"><button aria-current={activeFolder==="urgent"?"page":undefined} title="Письма с меткой «Срочно»" className={`flex h-[var(--folder-row)] w-full items-center gap-2 rounded-[var(--radius-sm)] px-2 text-left text-[13px] ${activeFolder==="urgent"?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--text-secondary)] hover:bg-[var(--hover)]"}`} onClick={()=>onFolderChange("urgent")}>
                  <AlertCircle size={15} className="shrink-0 text-[var(--error)]"/><span className="min-w-0 flex-1 truncate">Срочно</span><span className="shrink-0 rounded-full bg-[var(--error-bg)] px-1.5 text-[11px] font-medium text-[var(--error)] tabular-nums">{urgentCount}</span>
                </button></div>}
                <div className={`rounded-[var(--radius-sm)] ${favOver?"drop-target-active":""}`} onDragOver={e=>{if(drag){e.preventDefault();setFavOver(true);}}} onDragLeave={e=>{if(!e.currentTarget.contains(e.relatedTarget as Node))setFavOver(false);}} onDrop={e=>{e.preventDefault();if(drag){const next=favorites.filter(n=>n!==drag);next.push(drag);setFavorites(next);persist("imap-favorites:"+scope,next);}setFavOver(false);setDrag(null);setDragOver(null);document.body.classList.remove("barabachka-dragging");}}>
                  {favorites.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f,label(f),"__favorites"))}
                </div>
              </section>

              <section className="mb-2 border-t border-[var(--border)] pt-2">
                <div className="px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]">Почта</div>
                {([
                  {id:"sent" as Folder,label:"Отправленные",Icon:Send},
                  {id:"drafts" as Folder,label:"Черновики",Icon:FilePenLine},
                ]).map(({id,label:title,Icon})=>(
                  <button key={id} aria-current={activeFolder===id?"page":undefined} className={`flex h-[var(--folder-row)] w-full items-center gap-2 rounded-[var(--radius-sm)] px-2 text-left text-[13px] ${activeFolder===id?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--text-secondary)] hover:bg-[var(--hover)]"}`} onClick={()=>onFolderChange(id)}>
                    <Icon size={15}/><span className="min-w-0 flex-1 truncate">{title}</span>
                  </button>
                ))}
              </section>

              <section className="mb-2 border-t border-[var(--border)] pt-2">
                <button type="button" aria-expanded={allFoldersOpen} onClick={toggleAllFolders} className="flex h-7 w-full items-center gap-1 rounded px-2 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]">
                  {allFoldersOpen?<ChevronDown size={12}/>:<ChevronRight size={12}/>}<span className="flex-1 text-left">Все папки</span>
                  {accounts.length>0&&<span className="text-[10px] normal-case tracking-normal opacity-70">{accounts.length}</span>}
                </button>
                {allFoldersOpen&&<div className="section-reveal space-y-1">
                  {accounts.map(a=>{const rootFolders=remoteFolders.filter(f=>f.account===a);const delim=rootFolders.find(f=>f.delimiter)?.delimiter||"/";return <div key={a}>
                    <details open={a===account}><summary className="cursor-pointer truncate rounded px-2 py-1.5 text-xs font-medium text-[var(--text)] hover:bg-[var(--hover)]">{a}</summary><div className="pl-2">{Array.from(rootFor(a).children.entries()).map(([k,v])=>tree(v,a+"/"+k))}</div></details>
                    {onCreateFolder&&<button title="Новая папка в корне аккаунта" onClick={()=>void createFolderFor(a,"",delim)} disabled={folderBusy} className="mb-1 ml-2 flex items-center gap-1 rounded px-2 py-1 text-[11px] text-[var(--muted)] hover:bg-[var(--hover)]"><FolderPlus size={12}/>Новая папка</button>}
                  </div>;})}
                  <div className="border-t border-[var(--border)] pt-1">
                    <div className="group flex items-center gap-1 px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]">
                      <span className="flex-1">Группы</span>
                      <button title="Создать группу" aria-label="Создать группу" onClick={()=>void addGroup()} className="rounded p-1 hover:bg-[var(--hover)] hover:text-[var(--text)]"><Plus size={13}/></button>
                    </div>
                    {layout.groups.map(g=><div key={g.id} className={`rounded-[var(--radius-sm)] ${groupOver===g.id?"drop-target-active":""}`} onDragOver={e=>{if(drag||groupDrag){e.preventDefault();setGroupOver(g.id);}else e.preventDefault();}} onDragLeave={e=>{if(!e.currentTarget.contains(e.relatedTarget as Node))setGroupOver(old=>old===g.id?null:old);}} onDrop={e=>{e.preventDefault();if(drag)addTo(g.id,drag);else if(groupDrag&&groupDrag!==g.id){const items=layout.groups.filter(x=>x.id!==groupDrag);const source=layout.groups.find(x=>x.id===groupDrag);if(source){items.splice(items.findIndex(x=>x.id===g.id),0,source);save({...layout,groups:items});}}setDrag(null);setGroupDrag(null);setGroupOver(null);document.body.classList.remove("barabachka-dragging");}}>
                      <div className="flex items-center gap-1" draggable onDragStart={e=>{setGroupDrag(g.id);document.body.classList.add("barabachka-dragging");e.dataTransfer.setData("text/plain",g.id);}} onDragEnd={()=>{setGroupDrag(null);document.body.classList.remove("barabachka-dragging");}}>
                        <button className="flex h-7 flex-1 items-center gap-1 truncate px-2 text-left text-[12px] text-[var(--text-secondary)] hover:bg-[var(--hover)]" aria-expanded={!g.collapsed} onClick={()=>save({...layout,groups:layout.groups.map(x=>x.id===g.id?{...x,collapsed:!x.collapsed}:x)})}>{g.collapsed?<ChevronRight size={12}/>:<ChevronDown size={12}/>} {g.name}</button>
                        <button title="Переименовать группу" aria-label={"Переименовать группу "+g.name} onClick={async()=>{const name=(await dialogs.promptText({title:"Переименовать группу",label:"Название группы",initialValue:g.name,confirmLabel:"Сохранить"})??"").trim();if(name)save({...layout,groups:layout.groups.map(x=>x.id===g.id?{...x,name}:x)});}} className="rounded p-1 text-[var(--muted)] hover:text-[var(--text)]"><Pencil size={11}/></button>
                        <button title="Удалить виртуальную группу" aria-label={"Удалить группу "+g.name} onClick={async()=>{if(await dialogs.confirm({title:"Удалить группу?",message:"Папки и письма не изменятся — будет удалена только виртуальная группа «"+g.name+"».",confirmLabel:"Удалить",danger:true}))save({...layout,groups:layout.groups.filter(x=>x.id!==g.id)});}} className="rounded p-1 text-[var(--muted)] hover:text-[var(--error)]"><X size={11}/></button>
                      </div>
                      {(!g.collapsed||groupOver===g.id)&&<div className="section-reveal pl-3">{g.folders.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f,label(f),g.id,!favorites.includes(keyOf(f))))}</div>}
                    </div>)}
                  </div>
                  {layout.hidden.length>0&&<details className="border-t border-[var(--border)] pt-1"><summary className="cursor-pointer px-2 py-1 text-[11px] text-[var(--muted)]">Скрытые папки ({layout.hidden.length})</summary>{layout.hidden.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f))}</details>}
                  {folderError&&<p role="alert" className="px-2 text-[10px] text-[var(--error)]">{folderError}</p>}
                </div>}
              </section>

              <section className="mb-2 border-t border-[var(--border)] pt-2">
                <div className="flex items-center gap-1">
                  <button type="button" aria-expanded={labelsOpen} onClick={toggleLabels} className="flex h-7 min-w-0 flex-1 items-center gap-1 rounded px-2 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]">
                    {labelsOpen?<ChevronDown size={12}/>:<ChevronRight size={12}/>}<Tag size={11}/><span className="flex-1 text-left">Метки</span>
                    {labels.length>0&&<span className="text-[10px] normal-case tracking-normal opacity-70">{labels.length}</span>}
                  </button>
                  {onCreateLabel&&<button title="Создать метку" aria-label="Создать метку" onClick={()=>{setLabelsOpen(true);if(!labelsOpen)persist("sidebar-labels-open",true);setNewLabelOpen(v=>!v);}} className="rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><Plus size={13}/></button>}
                </div>
                {labelsOpen&&<div className="section-reveal mt-1">
                  {newLabelOpen&&<form className="mb-1 flex items-center gap-1 px-1" onSubmit={async e=>{e.preventDefault();const name=newLabelName.trim();if(!name||!onCreateLabel)return;try{await onCreateLabel(name,newLabelColor);setNewLabelName("");setNewLabelOpen(false);}catch(err){await dialogs.alert({title:"Не удалось создать метку",message:String(err),tone:"error"});}}}>
                    <input autoFocus aria-label="Название новой метки" value={newLabelName} onChange={e=>setNewLabelName(e.target.value)} placeholder="Название" className="h-6 min-w-0 flex-1 rounded border border-[var(--border)] bg-[var(--input)] px-1 text-xs"/>
                    <input type="color" aria-label="Цвет метки" value={newLabelColor} onChange={e=>setNewLabelColor(e.target.value)} className="h-6 w-6 border-0 bg-transparent p-0"/>
                    <button type="submit" className="rounded bg-[var(--accent)] px-1.5 py-0.5 text-[10px] text-[var(--on-accent)]">ОК</button>
                  </form>}
                  {labels.map(l=><div key={l.id} className="group flex items-center gap-1">
                    <button title={"Показать письма с меткой «"+l.name+"»"} aria-pressed={activeLabelId===l.id} onClick={()=>onLabelSelect?.(activeLabelId===l.id?null:l)} className={`flex h-[26px] min-w-0 flex-1 items-center gap-2 rounded px-2 text-left text-[13px] ${activeLabelId===l.id?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--text-secondary)] hover:bg-[var(--hover)]"}`}>
                      <span className="h-2.5 w-2.5 shrink-0 rounded-full" style={{background:l.color}}/><span className="truncate">{l.name}</span>
                    </button>
                    {onUpdateLabel&&!isUrgentLabel(l)&&<button title="Изменить метку" aria-label={"Изменить метку "+l.name} onClick={()=>void editLabel(l)} className="hidden rounded p-1 text-[var(--muted)] hover:text-[var(--text)] group-hover:block group-focus-within:block"><Pencil size={11}/></button>}
                  </div>)}
                  {labels.length===0&&!newLabelOpen&&<p className="px-2 py-1 text-[11px] text-[var(--muted)]">Меток пока нет</p>}
                </div>}
              </section>
            </>
          )}
        </nav>

        {/* Компактный индикатор состояния почты */}
        <div className="relative shrink-0 border-t border-[var(--border)] p-2">
          {statusOpen&&<div role="status" className="dialog-enter absolute bottom-full left-2 right-2 mb-1 rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--surface)] p-2 text-[11px] text-[var(--text)] shadow-[var(--elevation-sm)]">
            <p className="font-medium">{mailStatus?.label??"Состояние неизвестно"}</p>
            {mailStatus?.detail&&<p className="mt-1 text-[var(--muted)]">{mailStatus.detail}</p>}
            <div className="mt-2 flex flex-col gap-1">
              {onOpenJournal && <button type="button" onClick={()=>{setStatusOpen(false);onOpenJournal();}} className="flex w-full items-center justify-center gap-1 rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]"><Activity size={12}/>Журнал отправки</button>}
              {onOpenDiagnostics && <button type="button" onClick={()=>{setStatusOpen(false);onOpenDiagnostics();}} className="flex w-full items-center justify-center gap-1 rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]"><Activity size={12}/>Диагностика</button>}
            </div>
          </div>}
          <button type="button" aria-expanded={statusOpen} title={mailStatus?.detail||mailStatus?.label||"Состояние почты"} onClick={()=>setStatusOpen(v=>!v)} className="flex h-7 w-full items-center gap-2 rounded-[var(--radius-sm)] px-2 text-left text-[11px] text-[var(--text-secondary)] hover:bg-[var(--hover)]">
            <span className={`h-2 w-2 shrink-0 rounded-full ${statusDot[mailStatus?.state??"unknown"]} ${mailStatus?.state==="syncing"||mailStatus?.state==="connecting"?"animate-pulse":""}`}/>
            <span className="min-w-0 flex-1 truncate">{mailStatus?.label??"Состояние неизвестно"}</span>
            <RefreshCw size={11} className="shrink-0 opacity-60"/>
          </button>
        </div>
      </div>
    </aside>
  );
}
