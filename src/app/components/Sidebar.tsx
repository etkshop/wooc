"use client";

import { invoke } from "@tauri-apps/api/core";
import { folderName } from "./folderNames";
import { useState, useEffect } from "react";
import {
  Star,
  Inbox,
  Send,
  Trash2,
  ShieldAlert,
  Settings,
  SquarePen,
  FileText,
  Archive,
  ChevronDown,
  Mail,
  Command,
} from "lucide-react";

export type Folder =
  | "all-inbox"
  | `account:${string}`
  | "inbox"
  | "sent"
  | "drafts"
  | "archive"
  | "trash"
  | "spam"
  | `imap:${string}`;

export interface RemoteFolder { name: string; delimiter: string | null; attributes: string[] }

interface SidebarProps {
  activeFolder: Folder;
  onFolderChange: (folder: Folder) => void;
  onSettings: () => void;
  onCompose: () => void;
  account: string;
  connected: boolean;
  unreadCount: number;
  remoteFolders?: RemoteFolder[];
  accounts?: string[];
  collapsed?: boolean;
  onAddAccount?: () => void;
}

const folders = [
  { id: "inbox", label: "Входящие", icon: Inbox },
  { id: "sent", label: "Отправленные", icon: Send },
  { id: "drafts", label: "Черновики", icon: FileText },
  { id: "archive", label: "Архив", icon: Archive },
  { id: "trash", label: "Удалённые", icon: Trash2 },
  { id: "spam", label: "Спам", icon: ShieldAlert },
] as const;

export default function Sidebar({
  activeFolder,
  onFolderChange,
  onSettings,
  onCompose,
  account,
  connected,
  unreadCount,
  remoteFolders = [],
  accounts = [], collapsed = false, onAddAccount,
}: SidebarProps) {
  const [favorites, setFavorites] = useState<string[]>([]);
  useEffect(() => {
    try { const saved = JSON.parse(localStorage.getItem("imap-favorites:" + account) || "[]"); setFavorites(Array.isArray(saved) ? saved.filter(v => typeof v === "string") : []); } catch { setFavorites([]); }
  }, [account]);
  function toggle(name: string) {
    const next = favorites.includes(name) ? favorites.filter(f => f !== name) : [...favorites, name];
    setFavorites(next);
    try { localStorage.setItem("imap-favorites:" + account, JSON.stringify(next)); } catch {}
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
    try { setLayout({...empty(), ...JSON.parse(localStorage.getItem("imap-layout:"+account)||"{}")}); } catch {setLayout(empty());}
    setMenu(null);
    let active=true;
    void invoke<string|null>("load_layout",{account}).then(raw=>{if(active&&raw)setLayout({...empty(),...JSON.parse(raw)});}).catch(console.error);
    return ()=>{active=false;};
  },[account]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {if ((e.ctrlKey || e.metaKey) && e.code==="KeyK") {e.preventDefault();document.getElementById("folder-search")?.focus();}};
    window.addEventListener("keydown",key);return ()=>window.removeEventListener("keydown",key);
  },[]);
  function save(next: Layout) {setLayout(next);void invoke("save_layout",{account,payload:JSON.stringify(next)}).catch(console.error);try{localStorage.setItem("imap-layout:"+account,JSON.stringify(next));}catch{}}
  function addGroup() {const name=window.prompt("Название группы")?.trim();if(name)save({...layout,groups:[...layout.groups,{id:crypto.randomUUID(),name,folders:[],collapsed:false}]});}
  function addTo(id:string,name:string) {save({...layout,groups:layout.groups.map(g=>g.id===id?{...g,folders:[...new Set([...g.folders,name])]}:g)});}
  function move(name:string,target:string,group?:string) {
    if(name===target)return;
    const reorder=(items:string[])=>{const next=items.filter(x=>x!==name);const i=next.indexOf(target);next.splice(i<0?next.length:i,0,name);return next;};
    if(group)save({...layout,groups:layout.groups.map(g=>g.id===group?{...g,folders:reorder(g.folders)}:g)});
    else save({...layout,order:reorder([...new Set([...layout.order,...remoteFolders.map(f=>f.name)])])});
  }
  const label=(f:RemoteFolder)=>layout.aliases[f.name]||folderName(f.delimiter?f.name.split(f.delimiter).at(-1)||f.name:f.name);
  const byName=new Map(remoteFolders.map(f=>[f.name,f]));
  const ordered=[...remoteFolders].sort((a,b)=>(layout.order.indexOf(a.name)<0?Infinity:layout.order.indexOf(a.name))-(layout.order.indexOf(b.name)<0?Infinity:layout.order.indexOf(b.name)));
  type Node={label:string;folder?:RemoteFolder;children:Map<string,Node>};
  const root:Node={label:"",children:new Map()};
  for(const f of ordered){
    if(f.name.toUpperCase()==="INBOX"||layout.hidden.includes(f.name)||f.attributes.some(a=>/^(sent|drafts|archive|trash|junk)$/i.test(a)))continue;
    let node=root;
    const parts=f.delimiter?f.name.split(f.delimiter):[f.name];
    if(parts[0]?.toUpperCase()==="INBOX"&&parts.length>1)parts.shift();
    for(const part of parts){if(!node.children.has(part))node.children.set(part,{label:folderName(part),children:new Map()});node=node.children.get(part)!;}
    node.folder=f;
  }
  function row(f:RemoteFolder,title=label(f),group?:string){
    return <div key={f.name} className="relative min-w-0" draggable onDragStart={e=>{e.stopPropagation();setDrag(f.name);e.dataTransfer.setData("text/plain",f.name);}} onDragEnd={()=>setDrag(null)} onDragOver={e=>e.preventDefault()} onDrop={e=>{e.preventDefault();e.stopPropagation();if(drag)move(drag,f.name,group);setDrag(null);}}>
      <div className="flex items-center gap-1">
        <button disabled={f.attributes.some(a=>/noselect/i.test(a))} title={folderName(f.name)} onClick={()=>onFolderChange(`imap:${f.name}`)} onContextMenu={e=>{e.preventDefault();setMenu(menu===f.name?null:f.name);}} className={`h-[30px] min-w-0 flex-1 truncate rounded px-2 text-left text-[13px] ${activeFolder===`imap:${f.name}`?"bg-blue-500/15 text-blue-300":"text-zinc-400 hover:bg-white/5"}`}>{title}</button>
        <button title="Избранное" onClick={()=>toggle(f.name)} className="p-1 text-zinc-500"><Star size={13} fill={favorites.includes(f.name)?"currentColor":"none"}/></button>
        <button title="Действия" onClick={()=>setMenu(menu===f.name?null:f.name)} className="px-1 text-zinc-500">⋯</button>
      </div>
      {menu===f.name&&<div className="rounded border border-zinc-700 bg-[#23242c] p-1 text-xs">
        {layout.groups.map(g=><button key={g.id} className="block w-full p-1 text-left hover:bg-white/10" onClick={()=>{addTo(g.id,f.name);setMenu(null);}}>В группу: {g.name}</button>)}
        <button className="block p-1" onClick={()=>{const name=window.prompt("Отображаемое имя",label(f));if(name!==null)save({...layout,aliases:{...layout.aliases,[f.name]:name.trim()}});setMenu(null);}}>Переименовать в интерфейсе</button>
        <button className="block p-1" onClick={()=>{save({...layout,hidden:layout.hidden.includes(f.name)?layout.hidden.filter(n=>n!==f.name):[...layout.hidden,f.name]});setMenu(null);}}>{layout.hidden.includes(f.name)?"Показать в дереве":"Скрыть из дерева"}</button>
        {group&&<button className="block p-1" onClick={()=>{save({...layout,groups:layout.groups.map(g=>g.id===group?{...g,folders:g.folders.filter(n=>n!==f.name)}:g)});setMenu(null);}}>Убрать из группы</button>}
      </div>}
    </div>;
  }
  function tree(node:Node,key:string):React.ReactNode{
    if(!node.children.size)return node.folder?row(node.folder):null;
    return <details key={key} className="pl-2"><summary className="cursor-pointer truncate py-1 text-xs text-zinc-400">{node.folder?label(node.folder):node.label}</summary>{node.folder&&row(node.folder,"Открыть папку")}{Array.from(node.children.entries()).map(([k,v])=>tree(v,key+"/"+k))}</details>;
  }
  if(collapsed)return <aside className="flex h-full flex-col items-center gap-4 bg-[#15161b] py-4"><button title="Написать" onClick={onCompose}><SquarePen size={20}/></button><button title="Все входящие" onClick={()=>onFolderChange("all-inbox")}><Inbox size={20}/></button><button title="Настройки" onClick={onSettings}><Settings size={20}/></button></aside>;
  return (
    <aside className="flex h-full min-w-0 flex-col bg-[#15161b]">
      {/* Логотип */}
      <div className="flex h-16 shrink-0 items-center gap-3 px-5">
        <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-[#5271ff]">
          <Mail size={20} className="text-white" />
        </div>

        <span className="truncate text-base font-semibold tracking-tight">
          Barabachka
        </span>
      </div>

      {/* Аккаунт */}
      <button
        onClick={onSettings}
        className="mx-3 flex items-center gap-2 rounded-lg border border-[#2b2d36] bg-[#1d1e25] px-3 py-3 text-left hover:bg-[#25262e]"
      >
        <span
          className={`h-2 w-2 shrink-0 rounded-full ${
            connected ? "bg-emerald-400" : "bg-zinc-500"
          }`}
        />

        <span className="min-w-0 flex-1 truncate text-xs text-zinc-300">
          {account || "Подключить почту"}
        </span>

        <ChevronDown
          size={14}
          className="shrink-0 text-zinc-500"
        />
      </button>

      {/* Написать */}
      <div className="px-3 py-3">
        <button
          onClick={onCompose}
          disabled={!connected}
          className="flex w-full items-center justify-center gap-2 rounded-lg bg-[#5271ff] px-3 py-3 font-medium text-white transition-colors hover:bg-[#6480ff]"
        >
          <SquarePen size={17} />
          <span className="truncate">Написать</span>
        </button>
      </div>

      <div className="px-5 pb-3 text-[10px] font-semibold uppercase tracking-[0.16em] text-zinc-500">
        Почта
      </div>

      {/* Папки */}
      <nav className="min-h-0 flex-1 overflow-y-auto space-y-0 px-3">
        <button className="flex h-[30px] w-full items-center gap-2 rounded px-3 text-sm text-zinc-300 hover:bg-white/5" onClick={()=>onFolderChange("all-inbox")}><Inbox size={16}/>Все входящие<span className="ml-auto">{unreadCount||""}</span></button>
        {accounts.map(a=><button key={a} title={a} className={`block h-[30px] w-full truncate rounded px-3 text-left text-xs ${activeFolder===`account:${a}`?"bg-blue-500/15 text-blue-300":"text-zinc-400"}`} onClick={()=>onFolderChange(`account:${a}`)}>{a}</button>)}
        <button className="px-3 py-1 text-xs text-blue-400" onClick={onAddAccount}>+ Добавить аккаунт</button>
        {folders.map(({ id, label, icon: Icon }) => {
          const active = activeFolder === id;

          return (
            <button
              key={id}
              onClick={() => onFolderChange(id)}
              className={`flex h-[30px] w-full items-center gap-2 rounded-lg px-3 text-left transition-colors ${
                active
                  ? "bg-[#5271ff]/15 text-[#91a4ff]"
                  : "text-zinc-400 hover:bg-white/5 hover:text-zinc-200"
              }`}
            >
              <Icon size={17} className="shrink-0" />

              <span className="min-w-0 flex-1 truncate">
                {label}
              </span>

              {id === "inbox" && unreadCount > 0 && (
                <span className="text-xs tabular-nums">
                  {unreadCount}
                </span>
              )}
            </button>
          );
        })}
        <input id="folder-search" value={query} onChange={e=>setQuery(e.target.value)} placeholder="Найти папку · Ctrl+K" className="my-2 w-full rounded border border-zinc-700 bg-transparent px-2 py-1 text-xs"/>
        {query.trim()?remoteFolders.filter(f=>label(f).toLowerCase().includes(query.toLowerCase())).map(f=>row(f)): <>
        {favorites.length>0&&<div className="mt-3"><div className="px-2 text-xs text-zinc-500">Избранное</div>{favorites.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f))}</div>}
        <div className="mt-3 flex items-center justify-between px-2 text-xs text-zinc-500">Мои группы<button onClick={addGroup} title="Создать группу" className="text-lg">+</button></div>
        {layout.groups.map(g=><div key={g.id} onDragOver={e=>e.preventDefault()} onDrop={e=>{e.preventDefault();if(drag)addTo(g.id,drag);else if(groupDrag&&groupDrag!==g.id){const items=layout.groups.filter(x=>x.id!==groupDrag);const source=layout.groups.find(x=>x.id===groupDrag);if(source){items.splice(items.findIndex(x=>x.id===g.id),0,source);save({...layout,groups:items});}}setDrag(null);setGroupDrag(null);}}>
          <div className="flex items-center gap-1" draggable onDragStart={e=>{setGroupDrag(g.id);e.dataTransfer.setData("text/plain",g.id);}} onDragEnd={()=>setGroupDrag(null)}>
            <button className="h-[30px] flex-1 truncate text-left text-[13px]" onClick={()=>save({...layout,groups:layout.groups.map(x=>x.id===g.id?{...x,collapsed:!x.collapsed}:x)})}>{g.collapsed?"▸":"▾"} {g.name}</button>
            <button title="Переименовать группу" onClick={()=>{const name=window.prompt("Название группы",g.name)?.trim();if(name)save({...layout,groups:layout.groups.map(x=>x.id===g.id?{...x,name}:x)});}}>✎</button>
            <button title="Удалить виртуальную группу" onClick={()=>{if(window.confirm("Удалить только виртуальную группу?"))save({...layout,groups:layout.groups.filter(x=>x.id!==g.id)});}}>×</button>
          </div>
          {!g.collapsed&&<div className="pl-3">{g.folders.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f,label(f),g.id))}</div>}
        </div>)}
        <details className="mt-3"><summary className="cursor-pointer px-2 py-2 text-xs text-zinc-500">Папки сервера</summary>{Array.from(root.children.entries()).map(([k,v])=>tree(v,k))}</details>
        {layout.hidden.length>0&&<details><summary className="px-2 text-xs text-zinc-500">Скрытые папки</summary>{layout.hidden.map(n=>byName.get(n)).filter((f):f is RemoteFolder=>!!f).map(f=>row(f))}</details>}
        </>}
      </nav>

      {/* Нижняя навигация */}
      <div className="mt-auto border-t border-[#2b2d36] p-3">
        <button
          onClick={onSettings}
          className="flex h-10 w-full items-center gap-3 rounded-lg px-3 text-zinc-400 hover:bg-white/5 hover:text-white"
        >
          <Settings size={17} />
          <span className="truncate">Настройки</span>
        </button>

        <div className="mt-3 flex items-center gap-2 px-3 text-[11px] text-zinc-600">
          <Command size={12} />
          <span className="truncate">Keyboard-first mail</span>
        </div>
      </div>
    </aside>
  );
}