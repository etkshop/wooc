"use client";
import {useCallback,useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";

type Metric={operation:string;active:number;completed:number;samples:number;last_ms:number|null;p50_ms:number|null;p95_ms:number|null;max_ms:number|null};
type Queue={queue:string;available:boolean;statuses:{status:string;count:number}[]};
type Snapshot={metrics:Metric[];queues:Queue[];queue_error:boolean;queue_read_ms:number;foreground_pending:boolean;recent_pending:boolean};
const names:Record<string,string>={
  mail_local_read:"Локальное открытие письма",mail_body_request:"Запрос текста письма",mail_original_request:"Запрос оригинала письма",
  mail_imap_wait:"Ожидание канала IMAP",mail_imap_fetch:"IMAP-загрузка и сохранение",
  mail_body_save:"Сохранение текста",body_write_wait:"Текст: ожидание SQLite",body_write_transaction:"Текст: запись SQLite",
  mime_processing:"Разбор MIME и вложения",mime_write_wait:"MIME: ожидание SQLite",mime_write_transaction:"MIME: запись SQLite",
  document_parse:"Разбор документа",document_write_wait:"Документ: ожидание SQLite",document_write_transaction:"Документ: запись SQLite",
  visible_documents:"Документы открытого письма",background_mime_pass:"Фоновый проход MIME",background_document_pass:"Фоновый проход документов",background_crm_pass:"Фоновый проход CRM",
};
const queues:Record<string,string>={mime:"MIME",inn:"Извлечение ИНН",documents:"Задания документов",crm_headers:"CRM: заголовки",crm_originals:"CRM: оригиналы",outgoing:"Исходящие",moves:"Перемещения"};
const states:Record<string,string>={pending:"ожидают",running:"в работе",completed:"завершено",done:"завершено",failed:"ошибка",queued:"в очереди",sending:"отправка",accepted:"SMTP принято",append_pending:"ожидает IMAP",synced:"синхронизировано",uncertain:"неопределённо"};
const ms=(value:number|null)=>value===null?"—":value.toLocaleString("ru-RU",{maximumFractionDigits:2})+" мс";

export default function PerformanceDiagnostics(){
  const [snapshot,setSnapshot]=useState<Snapshot|null>(null);
  const [loading,setLoading]=useState(false);
  const [error,setError]=useState("");
  const [copied,setCopied]=useState(false);
  const sequence=useRef(0);
  const refresh=useCallback(async()=>{
    const id=++sequence.current;
    setLoading(true);setError("");setCopied(false);
    try{
      const data=await invoke<Snapshot>("performance_snapshot");
      if(sequence.current===id)setSnapshot(data);
    }catch{
      if(sequence.current===id)setError("Не удалось получить снимок производительности.");
    }finally{
      if(sequence.current===id)setLoading(false);
    }
  },[]);
  useEffect(()=>{void refresh();return()=>{sequence.current++;};},[refresh]);
  const report=snapshot?JSON.stringify(snapshot,null,2):"";
  const copy=async()=>{
    try{await navigator.clipboard.writeText(report);setCopied(true);}
    catch{setError("Автоматическое копирование недоступно. Скопируйте текст из отчёта ниже.");}
  };
  return <div className="mb-4 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h4 className="text-sm font-medium">Производительность</h4>
      <button type="button" disabled={loading} onClick={()=>void refresh()} className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50">{loading?"Обновление…":"Обновить"}</button>
    </div>
    <p className="mt-2 text-xs text-[var(--muted)]">Замеры за текущий запуск. P50 и P95 — последние 128 завершившихся операций; максимум — за сеанс. Включаются также операции, закончившиеся ошибкой или отменой. Время операций, а не процент ЦП. Снимок по запросу, без постоянного опроса.</p>
    {error&&<p role="alert" className="mt-2 text-xs text-[var(--error)]">{error}</p>}
    {snapshot&&<div className="mt-3 space-y-3 text-xs">
      <div className="flex flex-wrap gap-x-4 gap-y-1">
        <span>Приоритет открытого письма: {snapshot.foreground_pending?"активен":"нет"}</span>
        <span>Приоритет новых писем: {snapshot.recent_pending?"активен":"нет"}</span>
      </div>
      {snapshot.metrics.length===0?<p className="text-[var(--muted)]">Пока нет замеров. Откройте несколько писем и обновите снимок.</p>:<div className="overflow-x-auto">
        <table className="w-full text-left tabular-nums">
          <thead className="text-[var(--muted)]"><tr>{["Операция","Активно","Всего","P50","P95","Макс."].map(label=><th key={label} className="whitespace-nowrap px-1.5 py-1.5 font-normal">{label}</th>)}</tr></thead>
          <tbody>{snapshot.metrics.map(m=><tr key={m.operation} className="border-t border-[var(--border)]">
            <td className="min-w-[130px] px-1.5 py-2">{names[m.operation]??m.operation}</td>
            <td className="px-1.5 py-2">{m.active}</td><td className="px-1.5 py-2">{m.completed}</td>
            <td className="whitespace-nowrap px-1.5 py-2">{ms(m.p50_ms)}</td>
            <td className="whitespace-nowrap px-1.5 py-2">{ms(m.p95_ms)}</td>
            <td className="whitespace-nowrap px-1.5 py-2">{ms(m.max_ms)}</td>
          </tr>)}</tbody>
        </table>
      </div>}
      <div className="rounded-[var(--radius-sm)] border border-[var(--border)] p-2">
        <div className="flex flex-wrap justify-between gap-2"><p className="font-medium">Фоновые очереди</p><span className="text-[var(--muted)]">Снимок: {ms(snapshot.queue_read_ms)}</span></div>
        <p className="mt-1 text-[var(--muted)]">Сохранённые задания по статусам, включая историю и папки без активной обработки. Не число всех ещё не проанализированных документов.</p>
        {snapshot.queue_error?<p className="mt-2 text-[var(--error)]">Очереди недоступны. Повторите снимок позже.</p>:<div className="mt-2 grid gap-1.5">
          {snapshot.queues.map(q=><div key={q.queue} className="flex flex-wrap justify-between gap-x-3 gap-y-1">
            <span>{queues[q.queue]??q.queue}</span><span className="text-[var(--muted)]">{!q.available?"не инициализирована":q.statuses.length?q.statuses.map(s=>(states[s.status]??s.status)+": "+s.count.toLocaleString("ru-RU")).join(" · "):"нет записей"}</span>
          </div>)}
        </div>}
      </div>
      <details>
        <summary className="cursor-pointer font-medium">Технический отчёт</summary>
        <p className="mt-2 text-[var(--muted)]">Только агрегированные числа и статусы. Не содержит текста писем, адресов или ключей.</p>
        <textarea readOnly value={report} aria-label="Технический отчёт производительности" className="mt-2 h-32 w-full resize-y rounded border border-[var(--border)] bg-[var(--surface)] p-2 font-mono text-xs"/>
        <button type="button" onClick={()=>void copy()} className="mt-2 rounded border border-[var(--border)] px-3 py-1.5 hover:bg-[var(--hover)]">{copied?"Скопировано":"Скопировать отчёт"}</button>
      </details>
    </div>}
  </div>;
}
