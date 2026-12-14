"use client";
import {useEffect,useRef,useState} from "react";
import {Mail,Settings,X,Plus,Pencil,Trash2} from "lucide-react";
import type {ImapConfig} from "./ConnectModal";
type Props={open:boolean;accounts:ImapConfig[];active:string[];onClose:()=>void;onAdd:()=>void;onEdit:(a:ImapConfig)=>void;onRemove:(login:string)=>void};
export default function SettingsModal({open,accounts,active,onClose,onAdd,onEdit,onRemove}:Props){
 const ref=useRef<HTMLDialogElement>(null);
 const [confirm,setConfirm]=useState<string|null>(null);
 useEffect(()=>{const d=ref.current;if(open&&!d?.open)d?.showModal();else if(!open&&d?.open)d.close();},[open]);
 const action="flex items-center gap-2 rounded-md px-3 py-2 text-xs text-zinc-300 hover:bg-white/10";
 return <dialog ref={ref} onCancel={e=>{e.preventDefault();onClose();}} className="m-auto w-[800px] max-w-[calc(100vw-32px)] rounded-2xl border border-[#343640] bg-[#191a20] p-0 text-zinc-100 shadow-2xl backdrop:bg-black/75">
 <header className="flex items-center gap-3 border-b border-[#343640] px-5 py-4"><Settings size={19}/><h2 className="flex-1 font-semibold">Настройки Barabachka</h2><button aria-label="Закрыть" onClick={onClose}><X size={20}/></button></header>
 <div className="grid min-h-[420px] grid-cols-[180px_minmax(0,1fr)]">
 <nav className="border-r border-[#343640] p-3"><button aria-current="page" className="flex w-full items-center gap-2 rounded-lg bg-[#5271ff]/15 px-3 py-2 text-sm text-[#9badff]"><Mail size={17}/>Почта</button></nav>
 <section className="max-h-[70vh] overflow-y-auto p-5"><h3 className="text-lg font-semibold">Почтовые аккаунты</h3><p className="mb-5 mt-1 text-xs text-zinc-500">Управление подключениями IMAP</p>
 {accounts.map(a=><article key={a.login} className="mb-3 rounded-xl border border-[#343640] p-4"><div className="flex items-center gap-2"><Mail size={17} className="text-[#8197ff]"/><span className="min-w-0 flex-1 truncate text-sm font-medium">{a.login}</span></div><p className="mt-2 text-xs text-zinc-400">{a.host}:{a.port} · IMAP</p><p className="mt-2 text-xs text-zinc-400">{active.includes(a.login)?"● Подключение проверено":"○ Не подключён"} · {a.password?"Пароль сохранён":"Пароль не сохранён"}</p><div className="mt-3 flex flex-wrap gap-2 border-t border-[#343640] pt-2"><button className={action} onClick={()=>onEdit(a)}><Pencil size={14}/>Изменить / подключить</button><button className={action} onClick={()=>setConfirm(a.login)}><Trash2 size={14}/>Удалить</button></div>{confirm===a.login&&<div className="mt-2 rounded border border-red-500/30 p-3 text-xs">Удалить аккаунт из приложения? Письма на сервере останутся.<div className="mt-2 flex gap-3"><button className="text-red-400" onClick={()=>{onRemove(a.login);setConfirm(null);}}>Удалить</button><button onClick={()=>setConfirm(null)}>Отмена</button></div></div>}</article>)}
 <button onClick={onAdd} className="flex w-full items-center justify-center gap-2 rounded-lg bg-[#5271ff] p-3 text-sm text-white"><Plus size={17}/>Добавить аккаунт</button>
 </section></div></dialog>;
}
