"use client";
import {useEffect,useState,useRef} from "react";
import {listen} from "@tauri-apps/api/event";
import {invoke} from "@tauri-apps/api/core";
import {X,RefreshCw} from "lucide-react";
type Operation={operation_id:string;account_key:string;status:string;created_at:number;error:string|null;subject:string;recipient:string};
const labels:Record<string,string>={queued:"В очереди",sending:"Отправляется",accepted:"Отправлено (SMTP принято) · копия ожидает IMAP",uncertain:"Отправка не подтверждена",append_pending:"Отправлено · проверка копии IMAP",synced:"Отправлено · синхронизировано",failed:"Не отправлено"};
export default function OutgoingJournal({onClose}:{onClose:()=>void}){
 const [rows,setRows]=useState<Operation[]>([]);
 const [busy,setBusy]=useState(false);
 const [error,setError]=useState("");
 const [pendingOnly,setPendingOnly]=useState(false);
 const request=useRef(0);
 async function readRows(){const seq=++request.current;const next=await invoke<Operation[]>("list_outgoing_operations");if(seq===request.current)setRows(next);}
 async function refresh(id?:string,saveCopy=false){
  setBusy(true);setError("");
  try{
   if(id)await invoke(saveCopy?"save_sent_copy":"reconcile_sent_message",{operationId:id});
   await readRows();
  }catch(e){setError(String(e));try{await readRows();}catch{/* preserve original error */}}finally{setBusy(false);}
 }
 useEffect(()=>{let active=true;let off:(()=>void)|undefined;void listen("outgoing-operation-changed",()=>{if(active)void readRows().catch(console.error);}).then(fn=>{if(active){off=fn;void readRows().catch(console.error);}else fn();}).catch(console.error);void refresh();return()=>{active=false;off?.();};},[]);
 return <div role="dialog" aria-modal="true" aria-label="Журнал отправки" className="fixed inset-0 z-[100] flex items-center justify-center bg-black/50 p-6">
 <section className="flex max-h-[85vh] w-full max-w-4xl flex-col rounded-xl border border-[var(--border)] bg-[var(--surface)] text-[var(--text)] shadow-xl">
 <header className="flex items-center justify-between border-b border-[var(--border)] p-4"><h2 className="font-semibold">Журнал исходящих писем</h2><button aria-label="Закрыть" onClick={onClose}><X size={20}/></button></header>
 <div className="flex flex-wrap items-center gap-4 p-4"><button disabled={busy} onClick={()=>void refresh()} className="flex items-center gap-2 rounded border border-[var(--border)] px-3 py-2"><RefreshCw size={15}/>Обновить</button><label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={pendingOnly} onChange={e=>setPendingOnly(e.target.checked)}/>Только несинхронизированные</label></div>
 <p className="px-4 pb-2 text-xs text-[var(--muted)]">SMTP подтверждает приём письма сервером. IMAP отдельно сохраняет копию в «Отправленных». Проверка статуса и сохранение копии не отправляют письмо повторно.</p>
 {error&&<p role="alert" className="px-4 text-sm text-[var(--error)]">{error}</p>}
 <div className="min-h-0 overflow-auto p-4">{busy&&<p role="status">Загрузка…</p>}{!busy&&!rows.length&&<p>Операций пока нет.</p>}
 {rows.filter(r=>!pendingOnly||r.status!=="synced").map(r=><article key={r.operation_id} className="border-b border-[var(--border)] py-3"><div className="flex items-start justify-between gap-3"><div className="min-w-0"><p className="break-words font-medium">{r.subject||"Без темы"}</p><p className="break-words text-sm text-[var(--muted)]">{r.recipient}</p><p className="text-xs text-[var(--muted)]">{new Date(r.created_at*1000).toLocaleString("ru-RU")}</p></div><div className="shrink-0 text-right text-xs"><p>{labels[r.status]??r.status}</p>{r.status!=="synced"&&<button disabled={busy} onClick={()=>void refresh(r.operation_id)} className="mt-2 text-[var(--accent)]">Проверить статус</button>}{r.status==="accepted"&&<button type="button" disabled={busy} onClick={()=>void refresh(r.operation_id,true)} title="Сохранить только копию уже отправленного письма. SMTP не используется." className="mt-2 block ml-auto rounded border border-[var(--border)] px-2 py-1 text-[var(--accent)] disabled:opacity-50">Сохранить копию на сервере</button>}</div></div>{r.error&&<details className="mt-2 text-xs"><summary>{["accepted","append_pending","synced"].includes(r.status)?"Состояние копии IMAP":"Причина задержки или ошибки SMTP"}</summary><p className="break-all">{r.error}</p></details>}</article>)}</div>
 </section></div>;
}
