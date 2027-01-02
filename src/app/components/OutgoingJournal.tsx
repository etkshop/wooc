"use client";
import {useEffect,useState,useRef} from "react";
import {listen} from "@tauri-apps/api/event";
import {invoke} from "@tauri-apps/api/core";
import {X,RefreshCw} from "lucide-react";
import {isSentCopyPending,requiresOutgoingAttention} from "../mailStatus";
type Operation={operation_id:string;account_key:string;status:string;created_at:number;error:string|null;subject:string;recipient:string;warning_dismissed:boolean};
const canDismiss=(r:Operation)=>isSentCopyPending(r)&&requiresOutgoingAttention(r);
const labels:Record<string,string>={queued:"В очереди",sending:"Отправляется",accepted:"Отправлено · копия на сервере не подтверждена",uncertain:"Отправка не подтверждена",append_pending:"Отправлено · проверка копии IMAP",synced:"Отправлено · синхронизировано",failed:"Не отправлено"};
export default function OutgoingJournal({onClose}:{onClose:()=>void}){
 const [rows,setRows]=useState<Operation[]>([]);
 const [busy,setBusy]=useState(false);
 const [error,setError]=useState("");
 const [pendingOnly,setPendingOnly]=useState(true);
 const [confirmIds,setConfirmIds]=useState<string[]|null>(null);
 const [notice,setNotice]=useState("");
 const visible=rows.filter(r=>!pendingOnly||requiresOutgoingAttention(r));
 const oldIds=rows.filter(r=>canDismiss(r)&&r.created_at<=Date.now()/1000-86400).map(r=>r.operation_id);
 const request=useRef(0);
 async function readRows(){const seq=++request.current;const next=await invoke<Operation[]>("list_outgoing_operations");if(seq===request.current)setRows(next);}
 async function refresh(id?:string,saveCopy=false){
  setBusy(true);setError("");
  try{
   if(id)await invoke(saveCopy?"save_sent_copy":"reconcile_sent_message",{operationId:id});
   await readRows();
  }catch(e){setError(String(e));try{await readRows();}catch{/* preserve original error */}}finally{setBusy(false);}
 }
 async function dismiss(ids:string[]){
  setConfirmIds(null);setBusy(true);setError("");setNotice("");
  try{const count=await invoke<number>("dismiss_sent_warnings",{operationIds:ids});await readRows();setNotice("Закрыто предупреждений: "+count);}
  catch(e){setError(String(e));}finally{setBusy(false);}
 }
 async function restore(id:string){
  setBusy(true);setError("");setNotice("");
  try{await invoke("restore_sent_warning",{operationId:id});await readRows();}catch(e){setError(String(e));}finally{setBusy(false);}
 }
 useEffect(()=>{let active=true;let off:(()=>void)|undefined;void listen("outgoing-operation-changed",()=>{if(active)void readRows().catch(console.error);}).then(fn=>{if(active){off=fn;void readRows().catch(console.error);}else fn();}).catch(console.error);void refresh();return()=>{active=false;off?.();};},[]);
 return <div role="dialog" aria-modal="true" aria-label="Журнал отправки" className="fixed inset-0 z-[100] flex items-center justify-center bg-black/50 p-6">
 <section className="flex max-h-[85vh] w-full max-w-4xl flex-col rounded-xl border border-[var(--border)] bg-[var(--surface)] text-[var(--text)] shadow-xl">
 <header className="flex items-center justify-between border-b border-[var(--border)] p-4"><h2 className="font-semibold">Журнал исходящих писем</h2><button aria-label="Закрыть" onClick={onClose}><X size={20}/></button></header>
 <div className="flex flex-wrap items-center gap-4 p-4"><button disabled={busy} onClick={()=>void refresh()} className="flex items-center gap-2 rounded border border-[var(--border)] px-3 py-2"><RefreshCw size={15}/>Обновить</button><label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={pendingOnly} onChange={e=>setPendingOnly(e.target.checked)}/>Требуют внимания</label><button disabled={busy||!oldIds.length} onClick={()=>setConfirmIds(oldIds)} className="rounded border border-[var(--border)] px-3 py-2 text-sm disabled:opacity-50">Закрыть старые предупреждения ({oldIds.length})</button></div>
 <p className="px-4 pb-2 text-xs text-[var(--muted)]">SMTP подтверждает приём письма сервером. IMAP отдельно сохраняет копию в «Отправленных». Проверка статуса и сохранение копии не отправляют письмо повторно.</p>
 {confirmIds&&<div className="mx-4 mb-2 rounded border border-[var(--border)] p-3 text-sm" role="group" aria-label="Подтверждение закрытия предупреждений"><p>Закрыть предупреждения ({confirmIds.length})? Письма и вложения сохранятся. Серверная копия останется неподтверждённой до успешной сверки. Фоновая проверка продолжится.</p><div className="mt-2 flex gap-3"><button disabled={busy} onClick={()=>void dismiss(confirmIds)} className="rounded bg-[var(--accent)] px-3 py-1.5 text-[var(--on-accent)]">Закрыть</button><button onClick={()=>setConfirmIds(null)} className="px-3 py-1.5">Отмена</button></div></div>}
 {notice&&<p role="status" className="px-4 text-xs text-[var(--muted)]">{notice}</p>}
 {error&&<p role="alert" className="px-4 text-sm text-[var(--error)]">{error}</p>}
 <div className="min-h-0 overflow-auto p-4">{busy&&<p role="status">Загрузка…</p>}{!busy&&!visible.length&&<p className="text-sm text-[var(--muted)]">{pendingOnly?"Нет операций, требующих внимания.":"Операций пока нет."}</p>}
 {visible.map(r=><article key={r.operation_id} className="border-b border-[var(--border)] py-3"><div className="flex items-start justify-between gap-3"><div className="min-w-0"><p className="break-words font-medium">{r.subject||"Без темы"}</p><p className="break-words text-sm text-[var(--muted)]">{r.recipient}</p><p className="text-xs text-[var(--muted)]">{new Date(r.created_at*1000).toLocaleString("ru-RU")}</p></div><div className="shrink-0 text-right text-xs"><p>{r.warning_dismissed&&r.status!=="synced"?"Отправлено · предупреждение закрыто":(r.status==="accepted"&&!r.error?"Отправлено · сохраняется копия на сервере":labels[r.status]??r.status)}</p>{r.status!=="synced"&&<button disabled={busy} onClick={()=>void refresh(r.operation_id)} className="mt-2 text-[var(--accent)]">Проверить статус</button>}{r.status==="accepted"&&<button type="button" disabled={busy} onClick={()=>void refresh(r.operation_id,true)} title="Сохранить только копию уже отправленного письма. SMTP не используется." className="mt-2 block ml-auto rounded border border-[var(--border)] px-2 py-1 text-[var(--accent)] disabled:opacity-50">Сохранить копию на сервере</button>}{canDismiss(r)&&<button disabled={busy} onClick={()=>setConfirmIds([r.operation_id])} className="mt-2 ml-auto block text-[var(--muted)] underline">Закрыть предупреждение</button>}{r.warning_dismissed&&r.status!=="synced"&&<button disabled={busy} onClick={()=>void restore(r.operation_id)} className="mt-2 ml-auto block text-[var(--accent)]">Вернуть предупреждение</button>}</div></div>{r.warning_dismissed&&r.status!=="synced"&&<p className="mt-2 text-xs text-[var(--muted)]">Серверная копия не подтверждена. История сохранена.</p>}{r.error&&!r.warning_dismissed&&<p className="mt-2 break-words text-xs text-[var(--muted)]"><span className="font-medium">{["accepted","append_pending","synced"].includes(r.status)?"Копия IMAP: ":"Причина: "}</span>{r.error.replace(/^IMAP:\s*/,"")}</p>}</article>)}</div>
 </section></div>;
}
