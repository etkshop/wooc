"use client";

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { X, Save, Send, Paperclip, Maximize2, Minimize2 } from "lucide-react";

export interface Draft {
  attachments?: {name:string;mime:string;bytes:number[]}[];
  id?: string;
  accountKey?: string;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
  inReplyTo?: string;
  references?: string;
}

interface ComposeModalProps {
  accounts: {host:string;port:number;login:string}[];
  open: boolean;
  initialDraft: Draft;
  onClose: () => void;
  onSubmitted: (id:string) => void;
  onAccepted?: (draft:Draft) => void;
  onSave: (draft: Draft, stay?: boolean) => Promise<void>;
}

export default function ComposeModal({
  accounts,
  open,
  initialDraft,
  onClose,
  onSave,
  onSubmitted,
  onAccepted,
}: ComposeModalProps) {
  const [expanded,setExpanded]=useState(false);
  useEffect(()=>{if(!open)setExpanded(false);},[open]);
  const [account,setAccount]=useState("");
  const [busy,setBusy]=useState(false);
  const [operation,setOperation]=useState<string|null>(null);
  const [notice,setNotice]=useState("");
  const lock=useRef(false);
  async function send(){
    if(lock.current||operation||!account||!draft.to.trim())return;
    if(!window.confirm("Отправить письмо получателю "+draft.to+"?"))return;
    lock.current=true;setBusy(true);setNotice("");
    const id=crypto.randomUUID();setOperation(id);
    try{
      await saveQueue.current.catch(()=>{});
      const split=(v:string)=>v.split(/[;,]/).map(x=>x.trim()).filter(Boolean);
      const submission=await invoke<{operation_id:string;status:string}>("send_smtp_message",{accountKey:"smtp:"+account,operationId:id,draftId:draft.id,draft:{to:split(draft.to),cc:split(draft.cc),bcc:split(draft.bcc),subject:draft.subject,body:draft.body,in_reply_to:draft.inReplyTo??null,references:draft.references??null,attachments:draft.attachments??[]}});
      const status=submission.status;setOperation(submission.operation_id);
      if(["queued","sending","accepted","synced"].includes(status)){if(status==="accepted"||status==="synced")onAccepted?.(draft);if(draft.id)onSubmitted(draft.id);onClose();}else setNotice("Отправка не подтверждена. Не отправляйте повторно.");
    }catch(e){
      try{
        const saved=await invoke<{operation_id:string;status:string}|null>("outgoing_draft_submission",{draftId:draft.id});
        if(saved){setOperation(saved.operation_id);setNotice("Проверьте статус в журнале отправки.");}
        else{setOperation(null);setNotice("Отправка не начата: "+String(e));}
      }catch{setNotice("Статус неизвестен. Проверьте журнал отправки.");}
    }
    finally{lock.current=false;setBusy(false);}
  }
  async function check(){
    if(!operation||lock.current)return;
    lock.current=true;setBusy(true);
    try{const status=await invoke<string>("reconcile_sent_message",{operationId:operation});if(status==="accepted"||status==="synced"){onAccepted?.(draft);if(draft.id)onSubmitted(draft.id);onClose();}else setNotice("Статус: "+status);}
    catch(e){setNotice(String(e));}finally{lock.current=false;setBusy(false);}
  }
  const [draft, setDraft] = useState(initialDraft);
  const [dirty,setDirty]=useState(false);
  const [saveStatus,setSaveStatus]=useState("");
  const saveQueue=useRef<Promise<void>>(Promise.resolve());
  const revision=useRef(0);
  function persist(stay:boolean){
    const snapshot={...draft,accountKey:account?"smtp:"+account:undefined};
    const version=revision.current;
    setSaveStatus("Сохранение…");
    const task=saveQueue.current.catch(()=>{}).then(()=>onSave(snapshot,stay));
    saveQueue.current=task;
    return task.then(()=>{if(revision.current===version){setDirty(false);setSaveStatus("Сохранено");}}).catch(e=>{setSaveStatus("Ошибка сохранения: "+String(e));throw e;});
  }
  useEffect(()=>{
    if(!open||!dirty||!draft.id||busy||operation)return;
    const timer=window.setTimeout(()=>{void persist(true).catch(()=>{});},1000);
    return ()=>window.clearTimeout(timer);
  },[open,dirty,draft,account,busy,operation]);
  async function closeEditor(){
    if(lock.current)return;
    if(operation){if(draft.id)onSubmitted(draft.id);onClose();return;}
    lock.current=true;setBusy(true);
    try{if(dirty)await persist(true);else await saveQueue.current;onClose();}
    catch{}finally{lock.current=false;setBusy(false);}
  }
  async function saveEditor(){
    if(lock.current||operation)return;
    lock.current=true;setBusy(true);
    try{await persist(false);}catch{}finally{lock.current=false;setBusy(false);}
  }
  const [showCc, setShowCc] = useState(false);
  const [showBcc, setShowBcc] = useState(false);
  const dialogRef = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dialog = dialogRef.current;

    if (open && dialog && !dialog.open) {
      setDraft({...initialDraft,id:initialDraft.id??crypto.randomUUID()});
      revision.current++;setDirty(false);setSaveStatus("");
      setOperation(null);setNotice("");setAccount(initialDraft.accountKey?.replace(/^smtp:/,"")??"");
      setShowCc(Boolean(initialDraft.cc));
      setShowBcc(Boolean(initialDraft.bcc));
      dialog.showModal();
    }

    if (!open && dialog?.open) {
      dialog.close();
    }
  }, [open, initialDraft]);

  function update(key: keyof Draft, value: string) {
    revision.current++;setDirty(true);
    setDraft((previous) => ({
      ...previous,
      [key]: value,
    }));
  }

  const fileInput=useRef<HTMLInputElement>(null);
  async function addFiles(files:FileList|null){
    if(!files||lock.current)return;
    const selected=Array.from(files);
    if(selected.reduce((n,f)=>n+f.size,0)+(draft.attachments??[]).reduce((n,f)=>n+f.bytes.length,0)>16*1024*1024){setNotice("Общий размер вложений не должен превышать 16 МБ.");return;}
    lock.current=true;setBusy(true);
    try{
      const added=await Promise.all(selected.map(async f=>({name:f.name,mime:f.type||"application/octet-stream",bytes:Array.from(new Uint8Array(await f.arrayBuffer()))})));
      revision.current++;setDirty(true);setDraft(old=>({...old,attachments:[...(old.attachments??[]),...added]}));setNotice("");
    }catch(e){setNotice(String(e));}finally{lock.current=false;setBusy(false);}
  }
  const fieldClass =
    "min-w-0 flex-1 bg-transparent py-3 text-sm text-[var(--text)] placeholder:text-[var(--muted)]";

  return (
    <dialog
      ref={dialogRef}
      onCancel={(event) => {
        event.preventDefault();
        void closeEditor();
      }}
      className={`fixed m-0 max-h-[calc(100dvh-24px)] overflow-y-auto rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--text)] shadow-2xl backdrop:bg-black/40 ${expanded?"inset-3 h-[calc(100dvh-24px)] w-[calc(100vw-24px)] max-w-none":"bottom-3 left-auto right-3 top-auto w-[760px] max-w-[calc(100vw-24px)]"}`}
    >
      <header className="sticky top-0 z-10 flex h-14 items-center justify-between border-b border-[var(--border)] bg-[var(--surface)] px-5">
        <span className="mr-auto font-semibold">Новое письмо</span>
        <button type="button" aria-label={expanded?"Свернуть редактор":"Развернуть редактор"} title={expanded?"Свернуть редактор":"Развернуть редактор"} onClick={()=>setExpanded(v=>!v)} className="rounded p-2 text-[var(--muted)] hover:bg-[var(--hover)]">{expanded?<Minimize2 size={18}/>:<Maximize2 size={18}/>}</button>

        <button
          disabled={busy} onClick={()=>void closeEditor()}
          className="rounded p-2 text-[var(--muted)] hover:bg-white/5"
        >
          <X size={18} />
        </button>
      </header>

      <fieldset disabled={busy||!!operation} className="px-5">
        <label className="flex items-center gap-3 py-2 text-xs">От<select className="min-w-0 flex-1 bg-[var(--input)] p-2" value={account} onChange={e=>{revision.current++;setDirty(true);setAccount(e.target.value);}}><option value="">Выберите аккаунт</option>{accounts.map(a=>{const key=JSON.stringify([a.host,a.port,a.login]);return <option key={key} value={key}>{a.login}</option>;})}</select></label>
        <div className="flex items-center gap-3 border-b border-[var(--border)]">
          <label htmlFor="compose-to" className="w-12 text-xs text-[var(--muted)]">
            Кому
          </label>

          <input
            id="compose-to"
            value={draft.to}
            onChange={(e) => update("to", e.target.value)}
            placeholder="mail@example.com"
            className={fieldClass}
          />

          <button
            onClick={() => setShowCc(!showCc)}
            className="text-xs text-[var(--muted)] hover:text-white"
          >
            Cc
          </button>

          <button
            onClick={() => setShowBcc(!showBcc)}
            className="text-xs text-[var(--muted)] hover:text-white"
          >
            Bcc
          </button>
        </div>

        {showCc && (
          <div className="flex items-center gap-3 border-b border-[var(--border)]">
            <label htmlFor="compose-cc" className="w-12 text-xs text-[var(--muted)]">
              Копия
            </label>

            <input
              id="compose-cc"
              value={draft.cc}
              onChange={(e) => update("cc", e.target.value)}
              className={fieldClass}
            />
          </div>
        )}

        {showBcc && (
          <div className="flex items-center gap-3 border-b border-[var(--border)]">
            <label htmlFor="compose-bcc" className="w-12 text-xs text-[var(--muted)]">
              Bcc
            </label>

            <input
              id="compose-bcc"
              value={draft.bcc}
              onChange={(e) => update("bcc", e.target.value)}
              className={fieldClass}
            />
          </div>
        )}

        <div className="flex items-center gap-3 border-b border-[var(--border)]">
          <label htmlFor="compose-subject" className="w-12 text-xs text-[var(--muted)]">
            Тема
          </label>

          <input
            id="compose-subject"
            value={draft.subject}
            onChange={(e) => update("subject", e.target.value)}
            className={fieldClass}
          />
        </div>

        <textarea
          aria-label="Текст письма"
          value={draft.body}
          onChange={(e) => update("body", e.target.value)}
          placeholder="Напишите сообщение..."
          className={`${expanded?"h-[max(180px,calc(100dvh-340px))]":"h-72 max-h-[45vh]"} w-full resize-y bg-transparent py-5 text-sm leading-6 text-[var(--text)] placeholder:text-[var(--muted)]`}
        />
        <input ref={fileInput} type="file" multiple hidden onChange={e=>{void addFiles(e.target.files);e.target.value="";}}/>
        <button type="button" onClick={()=>fileInput.current?.click()} className="flex items-center gap-2 py-2 text-sm"><Paperclip size={16}/>Прикрепить файлы</button>
        <div className="max-h-28 overflow-auto">
          {(draft.attachments??[]).map((f,i)=><div key={i} className="flex items-center gap-2 py-1 text-xs"><Paperclip size={14}/><span className="min-w-0 flex-1 truncate">{f.name}</span><span>{Math.ceil(f.bytes.length/1024)} КБ</span><button type="button" aria-label={"Удалить "+f.name} onClick={()=>{revision.current++;setDirty(true);setDraft(old=>({...old,attachments:old.attachments?.filter((_,j)=>j!==i)}));}}><X size={14}/></button></div>)}
        </div>
      </fieldset>
      {notice&&<p role="status" className="px-5 text-xs">{notice}</p>}
      <footer className="sticky bottom-0 flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border)] bg-[var(--surface)] p-4">
        <button disabled={busy||!!operation||!account||!draft.to.trim()} onClick={()=>void send()} className="flex items-center gap-2 rounded bg-[var(--accent)] px-3 py-2 text-white disabled:opacity-50"><Send size={16}/>Отправить</button>
        {operation&&<button disabled={busy} onClick={()=>void check()}>Проверить статус</button>}
        <button disabled={busy||!!operation}
          onClick={()=>void saveEditor()}
          className="flex items-center gap-2 rounded-lg bg-[#5271ff] px-4 py-2.5 text-sm font-medium text-white hover:bg-[#6480ff]"
        >
          <Save size={16} />
          Сохранить черновик
        </button>

        <span className="text-xs text-[var(--muted)]">
          {saveStatus||"Локальный черновик"}
        </span>
      </footer>
    </dialog>
  );
}