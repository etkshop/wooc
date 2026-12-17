"use client";

import { invoke } from "@tauri-apps/api/core";
import { folderName } from "./folderNames";
import { useState, useEffect } from "react";
import {
  GripVertical,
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
} from "lucide-react";
import type { Label } from "./workspaceTypes";

export type Folder =
  | `mailbox:${string}`
  | "all-inbox"
  | `account:${string}`
  | "inbox"
  | "sent"
  | "local-sent"
  | "drafts"
  | "archive"
  | "trash"
  | "spam"
  | `imap:${string}`;

export interface RemoteFolder { account?: string; name: string; delimiter: string | null; attributes: string[] }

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
  onOpenTemplates?: () => void;
  onOpenRules?: () => void;
}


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
  accounts = [], collapsed = false, onAddAccount, onExpandWorkspace,
  labels = [], activeLabelId = null, onLabelSelect, onCreateLabel, onUpdateLabel, onCreateFolder, onRenameFolder,
  onOpenTemplates, onOpenRules,
}: SidebarProps) {
  const scope = "all-accounts-v2";
  async function restore(key:string,fallback:string){
    const raw=await invoke<string|null>("load_setting",{key});
    if(raw!==null)return JSON.parse(raw);
    const legacy=localStorage.getItem(key);
    if(legacy!==null){const value=JSON.parse(legacy);await invoke("save_setting",{key,payload:legacy});localStorage.removeItem(key);return value;}
    return JSON.parse(fallback);
  }
  function persist(key:string,value:unknown){void invoke("save_setting",{key,payload:JSON.stringify(value)}).catch(e=>window.alert("Не удалось сохранить настройки: "+String(e)));}
  const sectionLabels = {inbox:"Общие папки",favorites:"Избранное",groups:"Группы",accounts:"Аккаунты",hidden:"Скрытые папки"} as const;
  type Section = keyof typeof sectionLabels;
  const defaults: Section[] = ["inbox","favorites","groups","accounts","hidden"];
  const isSection = (value: unknown): value is Section => typeof value==="string" && Object.prototype.hasOwnProperty.call(sectionLabels,value);
  const [sectionOrder,setSectionOrder]=useState<Section[]>(defaults);
  useEffect(()=>{
    void restore("imap-section-order:"+scope,"[]").then(raw=>{if(Array.isArray(raw))setSectionOrder([...new Set([...raw.filter(isSection),...defaults])]);}).catch(console.error);
  },[]);
  function reorderSection(section:Section,index:number){
    const next=sectionOrder.filter(s=>s!==section);
    next.splice(Math.max(0,Math.min(index,next.length)),0,section);
    setSectionOrder(next);
    persist("imap-section-order:"+scope,next);
  }
  const [favorites, setFavorites] = useState<string[]>([]);
  useEffect(() => {
    void restore("imap-favorites:"+scope,"[]").then(saved=>setFavorites(Array.isArray(saved)?saved.filter(v=>typeof v==="string"):[])).catch(console.error);
  }, [scope]);
  function toggle(name: string) {
    const next = favorites.includes(name) ? favorites.filter(f => f !== name) : [...favorites, name];
    setFavorites(next);
    persist("imap-favorites:"+scope,next);
  }
  type Group = { id: string; name: string; folders: string[]; collapsed: boolean };
  type Layout = { groups: Group[]; order: string[]; hidden: string[]; aliases: Record<string,string> };
  const empty = (): Layout => ({groups:[],order:[],hidden:[],aliases:{}});
  const [layout,setLayout] = useState<Layout>(empty);
  const [menu,setMenu] = useState<string|null>(null);
  const [drag,setDrag] = useState<string|null>(null);
  const [groupDrag,setGroupDrag] = useState<string|null>(null);
  const [query,setQuery] = useState("");
  useEffect(() => {

    setMenu(null);
    let active=true;
    void invoke<string|null>("load_layout",{account:scope}).then(async raw=>{const legacy=localStorage.getItem("imap-layout:"+scope);const value=raw??legacy;if(value&&active)setLayout({...empty(),...JSON.parse(value)});if(!raw&&legacy)await invoke("save_layout",{account:scope,payload:legacy});if(legacy)localStorage.removeItem("imap-layout:"+scope);}).catch(console.error);
    return ()=>{active=false;};
  },[scope]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {if ((e.ctrlKey || e.metaKey) && e.code==="KeyK") {e.preventDefault();document.getElementById("folder-search")?.focus();}};
    window.addEventListener("keydown",key);return ()=>window.removeEventListener("keydown",key);
  },[]);
  function save(next: Layout) {setLayout(next);void invoke("save_layout",{account:scope,payload:JSON.stringify(next)}).catch(console.error);}
  function addGroup() {const name=window.prompt("Название группы")?.trim();if(name)save({...layout,groups:[...layout.groups,{id:crypto.randomUUID(),name,folders:[],collapsed:false}]});}
  function addTo(id:string,name:string) {save({...layout,groups:layout.groups.map(g=>g.id===id?{...g,folders:[...new Set([...g.folders,name])]}:g)});}
  function move(name:string,target:string,group?:string) {
    if(name===target)return;
    const reorder=(items:string[])=>{const next=items.filter(x=>x!==name);const i=next.indexOf(target);next.splice(i<0?next.length:i,0,name);return next;};
    if(group)save({...layout,groups:layout.groups.map(g=>g.id===group?{...g,folders:reorder(g.folders)}:g)});
    else save({...layout,order:reorder([...new Set([...layout.order,...remoteFolders.map(f=>JSON.stringify([f.account||account,f.name]))])])});
  }
  const keyOf=(f:RemoteFolder)=>JSON.stringify([f.account||account,f.name]);
  const label=(f:RemoteFolder)=>layout.aliases[keyOf(f)]||(f.name.toUpperCase()==="INBOX"?"Входящие":folderName(f.delimiter?f.name.split(f.delimiter).at(-1)||f.name:f.name));
  const byName=new Map(remoteFolders.map(f=>[keyOf(f),f]));
  const ordered=[...remoteFolders].sort((a,b)=>(layout.order.indexOf(keyOf(a))<0?Infinity:layout.order.indexOf(keyOf(a)))-(layout.order.indexOf(keyOf(b))<0?Infinity:layout.order.indexOf(keyOf(b))));
  type Node={label:string;folder?:RemoteFolder;children:Map<string,Node>};
  function rootFor(login:string){
    const root:Node={label:"",children:new Map()};
    for(const f of ordered){
      if(f.account!==login||layout.hidden.includes(keyOf(f)))continue;
      let node=root;
      const parts=f.delimiter?f.name.split(f.delimiter):[f.name];
      for(const part of parts){if(!node.children.has(part))node.children.set(part,{label:part.toUpperCase()==="INBOX"?"Входящие":folderName(part),children:new Map()});node=node.children.get(part)!;}
      node.folder=f;
    }
    return root;
  }
  function row(f:RemoteFolder,title=label(f),group?:string){
    const key=keyOf(f);
    return <div key={key} data-mail-drop-target={!f.attributes.some(a=>/trash|noselect/i.test(a)) ? `mailbox:${key}` : undefined} className="relative min-w-0" draggable onDragStart={e=>{e.stopPropagation();setDrag(key);e.dataTransfer.setData("text/plain",key);}} onDragEnd={()=>setDrag(null)} onDragOver={e=>{if((e.dataTransfer.types.includes("application/x-barabachka-email")||(!drag&&!groupDrag&&e.dataTransfer.types.includes("text/plain")))){if(f.attributes.some(a=>/trash|noselect/i.test(a)))return;e.preventDefault();e.dataTransfer.dropEffect="move";}else e.preventDefault();}} onDrop={e=>{e.preventDefault();e.stopPropagation();const plain=e.dataTransfer.getData("text/plain");const mail=e.dataTransfer.getData("application/x-barabachka-email")||(plain.startsWith("barabachka-email:")?plain.slice("barabachka-email:".length):"");if(mail){if(!f.attributes.some(a=>/trash|noselect/i.test(a)) && /^\d+$/.test(mail))onDropEmail(Number(mail),`mailbox:${key}`);return;}if(drag){if(group==="__favorites"){const next=favorites.filter(n=>n!==drag);next.splice(Math.max(0,next.indexOf(key)),0,drag);setFavorites(next);persist("imap-favorites:"+scope,next);}else move(drag,key,group);}setDrag(null);}}>
      <div className="group relative flex items-center gap-1">
        <button disabled={f.attributes.some(a=>/noselect/i.test(a))} title={(f.account||account)+" · "+folderName(f.name)} onClick={()=>onFolderChange(`mailbox:${key}`)} onContextMenu={e=>{e.preventDefault();setMenu(menu===key?null:key);}} className={`flex h-[30px] min-w-0 flex-1 items-center gap-2 rounded px-2 text-left text-[13px] ${activeFolder===`mailbox:${key}`?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)]"}`}><FolderIcon size={14} className="shrink-0 opacity-70"/><span className="truncate">{title}</span>{folderCounts[key]>0&&<span className="ml-auto text-xs tabular-nums">{folderCounts[key]}</span>}</button>
        <button title="Избранное" onClick={()=>toggle(key)} className="hidden p-1 text-[var(--muted)] group-hover:block group-focus-within:block"><Star size={13} fill={favorites.includes(key)?"currentColor":"none"}/></button>
        <button title="Действия" onClick={()=>setMenu(menu===key?null:key)} className="hidden px-1 text-[var(--muted)] group-hover:block group-focus-within:block">⋯</button>
      </div>
      {menu===key&&<div className="rounded border border-[var(--border)] bg-[var(--surface)] p-1 text-xs">
        {layout.groups.map(g=><button key={g.id} className="block w-full p-1 text-left hover:bg-white/10" onClick={()=>{addTo(g.id,key);setMenu(null);}}>В группу: {g.name}</button>)}
        <button className="block p-1" onClick={()=>{const name=window.prompt("Отображаемое имя",label(f));if(name!==null)save({...layout,aliases:{...layout.aliases,[key]:name.trim()}});setMenu(null);}}>Переименовать в интерфейсе</button>
        <button className="block p-1" onClick={()=>{save({...layout,hidden:layout.hidden.includes(key)?layout.hidden.filter(n=>n!==key):[...layout.hidden,key]});setMenu(null);}}>{layout.hidden.includes(key)?"Показать в дереве":"Скрыть из дерева"}</button>
        {group&&group!=="__favorites"&&<button className="block p-1" onClick={()=>{save({...layout,groups:layout.groups.map(g=>g.id===group?{...g,folders:g.folders.filter(n=>n!==key)}:g)});setMenu(null);}}>Убрать из группы</button>}
        {onCreateFolder&&!isSystemFolder(f)&&<button className="block p-1" onClick={()=>{setMenu(null);void createFolderFor(f.account||account,f.name,f.delimiter||"/");}}>Создать вложенную папку…</button>}
        {onRenameFolder&&!isSystemFolder(f)&&<button className="block p-1" onClick={()=>{setMenu(null);void renameFolderFor(f);}}>Переименовать / переместить на сервере…</button>}
        {favorites.includes(key)&&<button className="block p-1" onClick={()=>{toggle(key);setMenu(null);}}>Убрать из избранного</button>}
      </div>}
    </div>;
  }
  const [expanded,setExpanded]=useState<Record<string,boolean>>({});
  useEffect(()=>{void restore("expanded-folders","{}").then(setExpanded).catch(console.error);},[]);
  function toggleExpanded(key:string,open:boolean){const next={...expanded,[key]:!open};setExpanded(next);persist("expanded-folders",next);}
  function tree(node:Node,key:string):React.ReactNode{
    if(!node.children.size)return node.folder?row(node.folder):null;
    const open=expanded[key]??false;
    return <div key={key}><div className="flex items-center"><button className="w-5 shrink-0 text-xs text-[var(--muted)]" aria-label={open?"Свернуть":"Развернуть"} aria-expanded={open} onClick={()=>toggleExpanded(key,open)}>{open?"▾":"▸"}</button><div className="min-w-0 flex-1">{node.folder?row(node.folder):<button className="truncate text-xs" onClick={()=>toggleExpanded(key,open)}>{node.label}</button>}</div></div>{open&&<div className="pl-3">{Array.from(node.children.entries()).map(([k,v])=>tree(v,key+"/"+k))}</div>}</div>;
  }
  const [newLabelOpen,setNewLabelOpen]=useState(false);
  const [newLabelName,setNewLabelName]=useState("");
  const [newLabelColor,setNewLabelColor]=useState("#5271ff");
  const [folderBusy,setFolderBusy]=useState(false);
  const [folderError,setFolderError]=useState("");
  async function createFolderFor(accountLogin:string, parent:string, delimiter:string){
    if(!onCreateFolder||folderBusy)return;
    const name=window.prompt(parent?"Название вложенной папки в «"+folderName(parent)+"»":"Название новой папки")?.trim();
    if(!name)return;
    setFolderBusy(true);setFolderError("");
    try{await onCreateFolder(accountLogin,parent,name,delimiter);}catch(e){setFolderError(String(e));window.alert("Не удалось создать папку: "+String(e));}finally{setFolderBusy(false);}
  }
  async function renameFolderFor(f:RemoteFolder){
    if(!onRenameFolder||folderBusy)return;
    const delimiter=f.delimiter||"/";
    const current=f.name;
    const leaf=current.split(delimiter).at(-1)||current;
    const next=window.prompt("Новое имя папки (можно указать путь с разделителем для перемещения)",leaf)?.trim();
    if(!next||next===leaf)return;
    const parent=current.includes(delimiter)?current.slice(0,current.lastIndexOf(delimiter)+1):"";
    const full=parent+next;
    if(!window.confirm("Переименовать/переместить папку «"+folderName(current)+"» на сервере? Связи писем, меток и документов сохранятся."))return;
    setFolderBusy(true);setFolderError("");
    try{await onRenameFolder(f.account||account,current,full,delimiter);}catch(e){setFolderError(String(e));window.alert("Не удалось изменить папку: "+String(e));}finally{setFolderBusy(false);}
  }
  function isSystemFolder(f:RemoteFolder){
    if(f.name.toUpperCase()==="INBOX")return true;
    return f.attributes.some(a=>/^(\\|\\)?(inbox|sent|drafts|trash|junk|archive|all|flagged)$/i.test(a)||/noselect/i.test(a));
  }
  if(collapsed)return <aside aria-label="Быстрая навигация" className="mail-navigation flex h-full flex-col items-center gap-2 bg-[var(--sidebar)] py-3">
    <button title="Показать папки и письма" aria-label="Показать папки и письма" onClick={onExpandWorkspace} className="rounded-lg p-2 hover:bg-[var(--hover)]"><PanelLeftOpen size={20}/></button>
    <button title="Написать" aria-label="Написать" onClick={onCompose} className="rounded-lg p-2 hover:bg-[var(--hover)]"><SquarePen size={20}/></button>
    <button title="Все входящие" aria-label="Все входящие" onClick={()=>onFolderChange("all-inbox")} className="relative rounded-lg p-2 hover:bg-[var(--hover)]"><Inbox size={20}/>{unreadCount>0&&<span className="absolute right-0 top-0 h-2 w-2 rounded-full bg-[var(--accent)]"/>}</button>
    <button title="Настройки" aria-label="Настройки" onClick={onSettings} className="mt-auto rounded-lg p-2 hover:bg-[var(--hover)]"><Settings size={20}/></button>
  </aside>;
  return (
    <aside className="mail-navigation flex h-full min-w-0 bg-[var(--sidebar)]"><div className="flex w-11 shrink-0 flex-col items-center gap-2 border-r border-[var(--border)] py-3"><button title="Почта" aria-label="Почта" onClick={()=>onFolderChange("all-inbox")} className="rounded-lg bg-[var(--selected)] p-2"><Mail size={19}/></button><button title="Настройки" aria-label="Настройки" onClick={onSettings} className="mt-auto rounded-lg p-2 hover:bg-[var(--hover)]"><Settings size={19}/></button></div><div className="flex min-w-0 flex-1 flex-col">
      <div className="flex h-12 shrink-0 items-center px-3 text-sm font-semibold">Почта</div>
      {/* Написать */}
      <div className="px-3 py-2">
        <button
          onClick={onCompose}
          disabled={!connected}
          className="flex w-full items-center justify-center gap-2 rounded-md bg-[#5271ff] px-3 py-2 font-medium text-white transition-colors hover:bg-[#6480ff]"
        >
          <SquarePen size={17} />
          <span className="truncate">Написать</span>
        </button>
      </div>



      {/* Папки */}
      <nav className="min-h-0 flex-1 overflow-y-auto space-y-0 px-2">
        <input id="folder-search" value={query} onChange={e=>setQuery(e.target.value)} placeholder="Найти папку" className="my-2 w-full rounded border border-[var(--border)] bg-transparent px-2 py-1 text-xs"/>
        {!query.trim()&&<div className="mb-3 border-b border-[var(--border)] pb-2">
          <div className="flex items-center gap-1 px-1 py-1 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]">
            <Tag size={11}/><span className="flex-1">Метки</span>
            {onCreateLabel&&<button title="Создать метку" aria-label="Создать метку" onClick={()=>setNewLabelOpen(v=>!v)} className="rounded p-0.5 hover:bg-[var(--hover)]"><Plus size={13}/></button>}
          </div>
          {newLabelOpen&&<form className="mb-1 flex items-center gap-1 px-1" onSubmit={async e=>{e.preventDefault();const name=newLabelName.trim();if(!name||!onCreateLabel)return;try{await onCreateLabel(name,newLabelColor);setNewLabelName("");setNewLabelOpen(false);}catch(err){window.alert(String(err));}}}>
            <input autoFocus value={newLabelName} onChange={e=>setNewLabelName(e.target.value)} placeholder="Название" className="h-6 min-w-0 flex-1 rounded border border-[var(--border)] bg-transparent px-1 text-xs"/>
            <input type="color" aria-label="Цвет метки" value={newLabelColor} onChange={e=>setNewLabelColor(e.target.value)} className="h-6 w-6 border-0 bg-transparent p-0"/>
            <button type="submit" className="rounded bg-[var(--accent)] px-1.5 py-0.5 text-[10px] text-white">ОК</button>
          </form>}
          {labels.map(l=><div key={l.id} className="group flex items-center gap-1">
            <button title={"Показать письма с меткой «"+l.name+"»"} aria-pressed={activeLabelId===l.id} onClick={()=>onLabelSelect?.(activeLabelId===l.id?null:l)} className={`flex h-[26px] min-w-0 flex-1 items-center gap-2 rounded px-2 text-left text-[13px] ${activeLabelId===l.id?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)] hover:bg-[var(--hover)]"}`}>
              <span className="h-2.5 w-2.5 shrink-0 rounded-full" style={{background:l.color}}/><span className="truncate">{l.name}</span>
            </button>
            {onUpdateLabel&&<button title="Изменить метку" aria-label={"Изменить метку "+l.name} onClick={()=>{const name=window.prompt("Название метки",l.name)?.trim();if(!name)return;const color=window.prompt("Цвет метки (#RRGGBB)",l.color)?.trim()||l.color;if(!/^#[0-9a-fA-F]{6}$/.test(color)){window.alert("Некорректный цвет");return;}void onUpdateLabel({...l,name,color});}} className="hidden rounded p-1 text-[var(--muted)] hover:text-[var(--text)] group-hover:block"><Pencil size={11}/></button>}
          </div>)}
          {folderError&&<p className="px-1 text-[10px] text-red-400">{folderError}</p>}
        </div>}
        {query.trim()?remoteFolders.filter(f=>label(f).toLowerCase().includes(query.toLowerCase())).map(f=>row(f)): sectionOrder.map((section,index)=> (section==="hidden"&&!layout.hidden.length)||(section==="favorites"&&!favorites.length)?null:<section key={section} className="mb-3 border-t border-[var(--border)] pt-2" onDragOver={e=>{if(e.dataTransfer.types.includes("application/x-barabachka-section")){e.preventDefault();e.dataTransfer.dropEffect="move";}}} onDrop={e=>{const source=e.dataTransfer.getData("application/x-barabachka-section");if(!isSection(source))return;e.preventDefault();e.stopPropagation();reorderSection(source,index);}}>
          <div className="group flex items-center gap-1 px-2 py-1.5 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]">
            <span draggable onDragStart={e=>{e.dataTransfer.setData("application/x-barabachka-section",section);e.dataTransfer.effectAllowed="move";}} className="flex flex-1 cursor-grab items-center gap-1 active:cursor-grabbing" title="Перетащить раздел"><GripVertical size={11} className="hidden group-hover:block"/>{sectionLabels[section]}</span>
            <button title="Переместить раздел вверх" aria-label="Переместить раздел вверх" disabled={index===0} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 disabled:opacity-0 hover:text-white" onClick={()=>reorderSection(section,index-1)}>↑</button>
            <button title="Переместить раздел вниз" aria-label="Переместить раздел вниз" disabled={index===sectionOrder.length-1} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 disabled:opacity-0 hover:text-white" onClick={()=>reorderSection(section,index+1)}>↓</button>
            {section==="groups"&&<button title="Создать группу" aria-label="Создать группу" onClick={addGroup} className="rounded p-1 hover:bg-[var(--hover)]"><Plus size={14}/></button>}
            {section==="accounts"&&<button title="Добавить аккаунт" aria-label="Добавить аккаунт" onClick={onAddAccount} className="rounded p-1 hover:bg-[var(--hover)]"><Plus size={14}/></button>}
          </div>
          {section==="inbox"&&<>        <button className={`flex h-[28px] w-full items-center gap-2 rounded px-3 text-sm text-[var(--text)] ${activeFolder==="all-inbox"?"bg-[var(--selected)]":"hover:bg-[var(--hover)]"}`} onClick={()=>onFolderChange("all-inbox")}><Inbox size={16}/>Все входящие<span className="ml-auto">{unreadCount||""}</span></button>
</>}
          {section==="favorites"&&<>        <div>{favorites.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f,label(f),"__favorites"))}</div>
</>}
          {section==="groups"&&<>        
        {layout.groups.map(g=><div key={g.id} onDragOver={e=>e.preventDefault()} onDrop={e=>{e.preventDefault();if(drag)addTo(g.id,drag);else if(groupDrag&&groupDrag!==g.id){const items=layout.groups.filter(x=>x.id!==groupDrag);const source=layout.groups.find(x=>x.id===groupDrag);if(source){items.splice(items.findIndex(x=>x.id===g.id),0,source);save({...layout,groups:items});}}setDrag(null);setGroupDrag(null);}}>
          <div className="flex items-center gap-1" draggable onDragStart={e=>{setGroupDrag(g.id);e.dataTransfer.setData("text/plain",g.id);}} onDragEnd={()=>setGroupDrag(null)}>
            <button className="h-[28px] flex-1 truncate text-left text-[13px]" onClick={()=>save({...layout,groups:layout.groups.map(x=>x.id===g.id?{...x,collapsed:!x.collapsed}:x)})}>{g.collapsed?"▸":"▾"} {g.name}</button>
            <button title="Переименовать группу" onClick={()=>{const name=window.prompt("Название группы",g.name)?.trim();if(name)save({...layout,groups:layout.groups.map(x=>x.id===g.id?{...x,name}:x)});}}>✎</button>
            <button title="Удалить виртуальную группу" onClick={()=>{if(window.confirm("Удалить только виртуальную группу?"))save({...layout,groups:layout.groups.filter(x=>x.id!==g.id)});}}>×</button>
          </div>
          {!g.collapsed&&<div className="pl-3">{g.folders.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f,label(f),g.id))}</div>}
        </div>)}

</>}
          {section==="accounts"&&<>        
        {accounts.map(a=>{const rootFolders=remoteFolders.filter(f=>f.account===a);const delim=rootFolders.find(f=>f.delimiter)?.delimiter||"/";return <div key={a}>
          <details open={a===account}><summary className="cursor-pointer truncate py-2 text-xs text-[var(--text)]">{a}</summary><div className="pl-2">{Array.from(rootFor(a).children.entries()).map(([k,v])=>tree(v,a+"/"+k))}</div></details>
          {onCreateFolder&&<button title="Новая папка в корне аккаунта" onClick={()=>void createFolderFor(a,"",delim)} disabled={folderBusy} className="mb-1 ml-2 flex items-center gap-1 rounded px-2 py-1 text-[11px] text-[var(--muted)] hover:bg-[var(--hover)]"><FolderPlus size={12}/>Новая папка</button>}
        </div>;})}
</>}
          {section==="hidden"&&<>        {layout.hidden.length>0&&<details><summary className="px-2 text-xs text-[var(--muted)]">Скрытые папки</summary>{layout.hidden.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f))}</details>}
</>}
        </section>)}
      </nav>
      {(onOpenTemplates||onOpenRules)&&<div className="flex shrink-0 gap-1 border-t border-[var(--border)] px-2 py-2">
        {onOpenTemplates&&<button type="button" onClick={onOpenTemplates} className="flex-1 rounded px-2 py-1.5 text-[11px] text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]">Шаблоны</button>}
        {onOpenRules&&<button type="button" onClick={onOpenRules} className="flex-1 rounded px-2 py-1.5 text-[11px] text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]">Правила</button>}
      </div>}
      </div>
    </aside>
  );
}
