"use client";
import { useState } from "react";
import { X, Paperclip, Mail, UserRound } from "lucide-react";
import type { Email } from "./EmailList";

export default function ContactPanel({email,emails,onClose,onSelect}:{email:Email|null;emails:Email[];onClose:()=>void;onSelect:(email:Email)=>void}){
  const [tab,setTab]=useState<"history"|"files">("history");
  const address=email?.address.trim().toLowerCase();
  const history=address?emails.filter(e=>e.account===email?.account&&e.address.trim().toLowerCase()===address).sort((a,b)=>(b.timestamp??0)-(a.timestamp??0)):[];
  const files=history.flatMap(e=>(e.attachments??[]).map(file=>({email:e,file})));
  return <aside aria-label="Информация об отправителе" className="flex h-full w-[260px] shrink-0 flex-col border-l border-[var(--border)] bg-[var(--list)] text-[var(--text)]">
    <header className="flex h-14 shrink-0 items-center justify-between border-b border-[var(--border)] px-4 text-sm font-medium">Контакт<button title="Скрыть панель" aria-label="Скрыть панель" onClick={onClose} className="rounded p-2 hover:bg-[var(--hover)]"><X size={16}/></button></header>
    {!email?<div className="p-5 text-center text-sm text-[var(--muted)]"><UserRound className="mx-auto mb-3" size={28}/>Выберите письмо</div>:<>
      <div className="flex flex-col items-center gap-2 border-b border-[var(--border)] p-5 text-center">
        <div className="flex h-14 w-14 items-center justify-center rounded-full text-lg font-semibold text-white" style={{backgroundColor:email.color}}>{email.avatar}</div>
        <div className="max-w-full break-words font-semibold">{email.sender}</div>
        <div className="max-w-full break-all text-xs text-[var(--muted)]">{email.address}</div>
        <span className="text-xs text-[var(--muted)]">Отправитель выбранного письма</span>
      </div>
      <div role="tablist" className="flex shrink-0 border-b border-[var(--border)] text-xs">{(["history","files"] as const).map(t=><button key={t} role="tab" aria-selected={tab===t} onClick={()=>setTab(t)} className={`flex-1 border-b-2 px-2 py-3 ${tab===t?"border-[var(--accent)] text-[var(--accent)]":"border-transparent text-[var(--muted)]"}`}>{t==="history"?"Письма":"Вложения"}</button>)}</div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <p className="px-3 py-2 text-xs text-[var(--muted)]">{tab==="history"?"Загруженные письма отправителя":"Известные вложения загруженных писем"}</p>
        {tab==="history"?history.map(e=><button key={e.id} onClick={()=>onSelect(e)} className="block w-full border-b border-[var(--border)] px-3 py-3 text-left hover:bg-[var(--hover)]"><span className="flex items-center gap-2 text-xs text-[var(--muted)]"><Mail size={12}/>{e.date}</span><span className="mt-1 block truncate text-sm font-medium">{e.subject}</span><span className="mt-1 line-clamp-2 text-xs text-[var(--muted)]">{e.preview}</span></button>):files.length?files.map(({email:e,file},i)=><button key={i} onClick={()=>onSelect(e)} className="flex w-full items-center gap-2 border-b border-[var(--border)] p-3 text-left hover:bg-[var(--hover)]"><Paperclip size={15} className="shrink-0"/><span className="min-w-0"><span className="block truncate text-xs">{file.filename}</span><span className="block truncate text-xs text-[var(--muted)]">{e.subject}</span></span></button>):<p className="p-3 text-xs text-[var(--muted)]">Нет загруженных сведений о вложениях.</p>}
      </div>
    </>}
  </aside>;
}
