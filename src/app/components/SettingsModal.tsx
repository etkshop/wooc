"use client";
import {useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {Mail,Settings,X,Plus,Pencil,Trash2,FolderCog} from "lucide-react";
import {folderName} from "./folderNames";
import type {ImapConfig} from "./ConnectModal";
type ProcessingFolder={account:string;folder:string;mode?:"store"|"process"};
type FolderOption={account?:string;name:string;attributes:string[]};
type Props={onProcessingSaved:(folders:ProcessingFolder[])=>void;open:boolean;folders:FolderOption[];accounts:ImapConfig[];active:string[];onClose:()=>void;onAdd:()=>void;onEdit:(a:ImapConfig)=>void;onRemove:(login:string)=>void};
export default function SettingsModal({open,folders,accounts,active,onProcessingSaved,onClose,onAdd,onEdit,onRemove}:Props){
 const [section,setSection]=useState<"mail"|"processing">("mail");
 const [selected,setSelected]=useState<ProcessingFolder[]>([]);
 const [ready,setReady]=useState(false);
 const [saving,setSaving]=useState(false);
 const [error,setError]=useState("");
 useEffect(()=>{if(!open)return;let active=true;setReady(false);setError("");void invoke<string|null>("load_setting",{key:"processing-folders"}).then(raw=>{if(active){setSelected(raw?JSON.parse(raw):[]);setReady(true);}}).catch(()=>{if(active)setError("Не удалось загрузить настройки обработки");});return()=>{active=false;};},[open]);
 const saveProcessing=async()=>{setSaving(true);setError("");try{await invoke("save_setting",{key:"processing-folders",payload:JSON.stringify(selected)});onProcessingSaved(selected);}catch{setError("Не удалось сохранить настройки");}finally{setSaving(false);}};
 const ref=useRef<HTMLDialogElement>(null);
 const [confirm,setConfirm]=useState<string|null>(null);
 useEffect(()=>{const d=ref.current;if(open&&!d?.open)d?.showModal();else if(!open&&d?.open)d.close();},[open]);
 const action="flex items-center gap-2 rounded-md px-3 py-2 text-xs text-zinc-300 hover:bg-white/10";
 return <dialog ref={ref} onCancel={e=>{e.preventDefault();onClose();}} className="m-auto w-[800px] max-w-[calc(100vw-32px)] rounded-2xl border border-[#343640] bg-[#191a20] p-0 text-zinc-100 shadow-2xl backdrop:bg-black/75">
 <header className="flex items-center gap-3 border-b border-[#343640] px-5 py-4"><Settings size={19}/><h2 className="flex-1 font-semibold">Настройки Barabachka</h2><button aria-label="Закрыть" onClick={onClose}><X size={20}/></button></header>
 <div className="grid min-h-[420px] grid-cols-[180px_minmax(0,1fr)]">
 <nav className="border-r border-[#343640] p-3">{([{id:"mail",label:"Почта",Icon:Mail},{id:"processing",label:"Обработка",Icon:FolderCog}] as const).map(({id,label,Icon})=><button key={id} onClick={()=>setSection(id)} aria-current={section===id?"page":undefined} className={`mb-1 flex w-full items-center gap-2 rounded-lg px-3 py-2 text-sm ${section===id?"bg-[#5271ff]/15 text-[#9badff]":"text-zinc-400 hover:bg-white/5"}`}><Icon size={17}/>{label}</button>)}</nav>
 <section className="max-h-[70vh] overflow-y-auto p-5">{section==="mail"?<><h3 className="text-lg font-semibold">Почтовые аккаунты</h3><p className="mb-5 mt-1 text-xs text-zinc-500">Управление подключениями IMAP</p>
 {accounts.map(a=><article key={a.login} className="mb-3 rounded-xl border border-[#343640] p-4"><div className="flex items-center gap-2"><Mail size={17} className="text-[#8197ff]"/><span className="min-w-0 flex-1 truncate text-sm font-medium">{a.login}</span></div><p className="mt-2 text-xs text-zinc-400">{a.host}:{a.port} · IMAP</p><p className="mt-2 text-xs text-zinc-400">{active.includes(a.login)?"● Подключение проверено":"○ Не подключён"} · {a.password?"Пароль сохранён":"Пароль не сохранён"}</p><div className="mt-3 flex flex-wrap gap-2 border-t border-[#343640] pt-2"><button className={action} onClick={()=>onEdit(a)}><Pencil size={14}/>Изменить / подключить</button><button className={action} onClick={()=>setConfirm(a.login)}><Trash2 size={14}/>Удалить</button></div>{confirm===a.login&&<div className="mt-2 rounded border border-red-500/30 p-3 text-xs">Удалить аккаунт из приложения? Письма на сервере останутся.<div className="mt-2 flex gap-3"><button className="text-red-400" onClick={()=>{onRemove(a.login);setConfirm(null);}}>Удалить</button><button onClick={()=>setConfirm(null)}>Отмена</button></div></div>}</article>)}
 <button onClick={onAdd} className="flex w-full items-center justify-center gap-2 rounded-lg bg-[#5271ff] p-3 text-sm text-white"><Plus size={17}/>Добавить аккаунт</button>
 </>:<><h3 className="text-lg font-semibold">Обработка</h3><p className="mb-5 mt-1 text-xs text-zinc-500">Выберите режим хранения для каждой папки. Только индекс — без автоматической загрузки файлов.</p>
 {accounts.map(a=>{const account=JSON.stringify([a.host,a.port,a.login]);const names=Array.from(new Set(["INBOX",...folders.filter(f=>f.account===a.login&&!f.attributes.some(x=>x.toLowerCase().includes("noselect"))).map(f=>f.name)]));return <article key={account} className="mb-3 rounded-xl border border-[#343640] p-4"><h4 className="mb-3 text-sm font-medium">{a.login}</h4>{names.map(folder=><label key={folder} className="flex items-center gap-2 py-1 text-sm text-zinc-300"><span className="min-w-0 flex-1 break-all">{folderName(folder)}</span><select className="max-w-[210px] rounded-md border border-[#343640] bg-[#191a20] p-2 text-xs" disabled={!ready||saving} value={selected.find(f=>f.account===account&&f.folder===folder)?.mode??(selected.some(f=>f.account===account&&f.folder===folder)?"process":"index")} onChange={e=>{const mode=e.target.value;setSelected(old=>{const rest=old.filter(f=>f.account!==account||f.folder!==folder);return mode==="store"||mode==="process"?[...rest,{account,folder,mode}]:rest;});}}><option value="index">Только индекс</option><option value="store">Хранение файлов</option><option value="process">Хранение и обработка</option></select></label>)}</article>})}
 {error&&<p className="mb-3 text-xs text-red-400">{error}</p>}
 <button disabled={!ready||saving} onClick={()=>void saveProcessing()} className="rounded-lg bg-[#5271ff] px-4 py-2 text-sm text-white disabled:opacity-50">{saving?"Сохранение…":"Сохранить"}</button></>}
 </section></div></dialog>;
}
