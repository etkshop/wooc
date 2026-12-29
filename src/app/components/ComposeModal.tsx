"use client";

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { X, Save, Send, Paperclip, Maximize2, Minimize2, FilePlus2 } from "lucide-react";
import HtmlEditor from "./HtmlEditor";
import RecipientInput from "./RecipientInput";
import TemplatePicker, { renderTemplate } from "./TemplatePicker";
import type { MailTemplate, Signature } from "./workspaceTypes";
import { sanitizeHtml, textToHtml } from "./sanitize";
import { useDialogs } from "./Dialogs";
import { confirmInvoiceSend } from "./invoicePreflight";
import { addDraftAttachments, type DraftAttachment } from "./draftAttachments";

export interface Draft {
  attachments?: DraftAttachment[];
  id?: string;
  accountKey?: string;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
  html?: string;
  signatureId?: string;
  signatureContext?: "new" | "reply" | "forward";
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
  templates?: MailTemplate[];
  onManageTemplates?: () => void;
  onReloadTemplates?: () => void;
}

export default function ComposeModal({
  accounts,
  open,
  initialDraft,
  onClose,
  onSave,
  onSubmitted,
  onAccepted,
  templates = [],
  onManageTemplates,
  onReloadTemplates,
}: ComposeModalProps) {
  const dialogs = useDialogs();
  const [expanded,setExpanded]=useState(false);
  useEffect(()=>{if(!open)setExpanded(false);},[open]);
  const [account,setAccount]=useState("");
  const [busy,setBusy]=useState(false);
  const [operation,setOperation]=useState<string|null>(null);
  const [notice,setNotice]=useState("");
  const lock=useRef(false);
  const [signatures,setSignatures]=useState<Signature[]>([]);
  const [signaturesFor,setSignaturesFor]=useState("");
  const [senderName,setSenderName]=useState<string|undefined>(undefined);

  async function send(){
    if(lock.current||operation||!account||!draft.to.trim())return;
    lock.current=true;setBusy(true);setNotice("");
    try{if(!await confirmInvoiceSend(dialogs,account,draft.inReplyTo,draft.to,draft.attachments)){lock.current=false;setBusy(false);return;}}catch{lock.current=false;setBusy(false);return;}
    const id=crypto.randomUUID();setOperation(id);
    try{
      await saveQueue.current.catch(()=>{});
      const split=(v:string)=>v.split(/[;,]/).map(x=>x.trim()).filter(Boolean);
      const html = draft.html ?? textToHtml(draft.body);
      const submission=await invoke<{operation_id:string;status:string}>("send_smtp_message",{accountKey:"smtp:"+account,operationId:id,draftId:draft.id,draft:{to:split(draft.to),cc:split(draft.cc),bcc:split(draft.bcc),subject:draft.subject,body:draft.body,html,signature_id:draft.signatureId===undefined?null:draft.signatureId,in_reply_to:draft.inReplyTo??null,references:draft.references??null,attachments:draft.attachments??[]}});
      const status=submission.status;setOperation(submission.operation_id);
      if(status==="accepted"||status==="append_pending"||status==="synced"){onAccepted?.(draft);if(draft.id)onSubmitted(draft.id);onClose();}
      else if(status==="queued"||status==="sending"){setNotice("Письмо поставлено в очередь отправки. Повторно отправлять не нужно — проверьте статус.");}
      else{setNotice("Отправка не подтверждена. Не отправляйте повторно — проверьте журнал отправки.");}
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
    try{const status=await invoke<string>("reconcile_sent_message",{operationId:operation});if(status==="accepted"||status==="append_pending"||status==="synced"){onAccepted?.(draft);if(draft.id)onSubmitted(draft.id);onClose();}else if(status==="queued"||status==="sending")setNotice("Письмо ещё в очереди на отправке. Повторно отправлять не нужно.");else setNotice("Статус: "+status);}
    catch(e){setNotice(String(e));}finally{lock.current=false;setBusy(false);}
  }
  const [draft, setDraft] = useState(initialDraft);
  // A queued submission completes asynchronously, independently of copying to Sent.
  useEffect(()=>{
    if(!open||!operation||busy)return;
    let active=true;let off:(()=>void)|undefined;
    const refresh=async()=>{
      try{
        const result=await invoke<{status:string;error?:string|null}>("outgoing_operation_status",{operationId:operation});
        if(!active)return;
        if(["accepted","append_pending","synced"].includes(result.status)){
          active=false;onAccepted?.(draft);if(draft.id)onSubmitted(draft.id);onClose();
        }else if(result.status==="queued"||result.status==="sending"){
          setNotice((result.status==="queued"?"В очереди отправки.":"Отправляется.")+(result.error?" "+result.error:""));
        }else setNotice("Отправка не подтверждена. Не отправляйте повторно. "+(result.error??"Проверьте журнал отправки."));
      }catch(e){if(active)setNotice("Не удалось прочитать статус: "+String(e));}
    };
    void listen<string>("outgoing-operation-changed",({payload})=>{if(payload===operation&&active)void refresh();}).then(fn=>{if(active){off=fn;void refresh();}else fn();}).catch(console.error);
    void refresh();
    return()=>{active=false;off?.();};
  },[open,operation,busy]);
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

  // Load account signatures and select the default only for drafts without an explicit choice.
  useEffect(()=>{
    setSignatures([]);setSignaturesFor("");
    if(!open||!account)return;
    let active=true;
    void invoke<Signature[]>("list_signatures",{account:"smtp:"+account}).then(rows=>{if(active){setSignatures(rows);setSignaturesFor(account);}}).catch(()=>{if(active){setSignatures([]);setSignaturesFor(account);}});
    void invoke<string|null>("load_setting",{key:"smtp:"+account}).then(raw=>{
      if(!active)return;
      try{const cfg=raw?JSON.parse(raw) as {display_name?:string}:null;setSenderName(cfg?.display_name?.trim()||undefined);}catch{setSenderName(undefined);}
    }).catch(()=>{if(active)setSenderName(undefined);});
    return ()=>{active=false;};
  },[open,account]);

  useEffect(()=>{
    if(!open||!account||signaturesFor!==account)return;
    setDraft(prev=>{
      if(prev.signatureId!==undefined)return prev;
      const ctx=prev.signatureContext??"new";
      const chosen=signatures.find(s=>ctx==="reply"?s.isDefaultReply:ctx==="forward"?s.isDefaultForward:s.isDefaultNew);
      return {...prev, signatureId: chosen?.id ?? ""};
    });
  },[open,account,signatures,signaturesFor]);

  function update(key: keyof Draft, value: string) {
    revision.current++;setDirty(true);
    setDraft((previous) => ({
      ...previous,
      [key]: value,
    }));
  }
  function updateBody(html: string, text: string) {
    revision.current++;setDirty(true);
    setDraft(previous => ({...previous, html, body: text}));
  }
  function selectAccount(next: string) {
    revision.current++;setDirty(true);
    setAccount(next);
    setDraft(previous => ({...previous, signatureId: undefined}));
  }

  const selectedSignature = signatures.find(s => s.id === draft.signatureId);
  const templateVars: Record<string,string|undefined> = {
    recipient_name: (() => {
      const first = draft.to.split(/[;,]/)[0]?.trim() ?? "";
      const m = first.match(/^([^<]+)<[^>]+>$/);
      return m ? m[1].trim() : undefined;
    })(),
    recipient_email: draft.to.split(/[;,]/)[0]?.trim() || undefined,
    sender_name: senderName,
    organization: undefined,
    current_date: new Date().toLocaleDateString("ru-RU"),
  };

  async function insertTemplate(t: MailTemplate, bodyHtml: string, bodyText: string, subject: string) {
    if(operation)return;
    const hasContent=draft.body.trim();
    if(hasContent&&!await dialogs.confirm({title:"Заменить текст шаблоном?",message:"Уже написанный текст будет заменён шаблоном «"+t.name+"».",confirmLabel:"Заменить"}))return;
    const html=bodyHtml?sanitizeHtml(bodyHtml):textToHtml(bodyText);
    let replaceSubject=!draft.subject.trim();
    if(subject&&!replaceSubject){
      replaceSubject=await dialogs.confirm({title:"Заменить тему?",message:"Тема письма: «"+draft.subject+"» → «"+subject+"».",confirmLabel:"Заменить тему",cancelLabel:"Оставить текущую"});
    }
    revision.current++;setDirty(true);
    setDraft(prev=>({...prev,html,body:bodyText,subject:subject&&replaceSubject?subject:prev.subject}));
    setNotice("Шаблон вставлен. Письмо не отправлено.");
  }
  async function saveAsTemplate() {
    if(!draft.body.trim()&&!(draft.html??"").trim()){setNotice("Добавьте текст письма перед сохранением шаблона.");return;}
    const name=(await dialogs.promptText({title:"Сохранить как шаблон",label:"Название шаблона",initialValue:draft.subject.slice(0,40),confirmLabel:"Сохранить"})??"").trim();
    if(!name)return;
    try{
      await invoke("save_template",{template:{id:"",name,subject:draft.subject,bodyText:draft.body,bodyHtml:sanitizeHtml(draft.html??textToHtml(draft.body)),category:"Быстрый ответ",favorite:false}});
      setNotice("Текущий текст сохранён как шаблон.");
      onReloadTemplates?.();
    }catch(e){setNotice("Не удалось сохранить шаблон: "+String(e));}
  }

  const fileInput=useRef<HTMLInputElement>(null);
  async function addFiles(files:FileList|null){
    if(!files||!files.length||lock.current)return;
    lock.current=true;setBusy(true);
    try{
      const result=await addDraftAttachments(draft.attachments??[],files);
      if(result.error){setNotice(result.error);return;}
      revision.current++;setDirty(true);setDraft(old=>({...old,attachments:result.attachments}));setNotice("");
    }catch(e){setNotice(String(e));}finally{lock.current=false;setBusy(false);}
  }
  const fieldClass =
    "min-w-0 flex-1 bg-transparent py-3 text-sm text-[var(--text)] placeholder:text-[var(--muted)]";

  return (
    <dialog
      ref={dialogRef}
      aria-label={draft.signatureContext==="forward"?"Пересылка письма":draft.signatureContext==="reply"?"Ответ на письмо":"Новое письмо"}
      onCancel={(event) => {
        event.preventDefault();
        void closeEditor();
      }}
      className={`fixed m-0 flex max-h-[calc(100dvh-24px)] flex-col overflow-hidden rounded-[var(--radius-dialog)] border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--text)] shadow-[var(--elevation-lg)] backdrop:bg-black/40 ${expanded?"inset-3 h-[calc(100dvh-24px)] w-[calc(100vw-24px)] max-w-none":"bottom-3 left-auto right-3 top-auto w-[760px] max-w-[calc(100vw-24px)]"}`}
    >
      <header className="flex h-12 shrink-0 items-center justify-between border-b border-[var(--border)] bg-[var(--surface)] px-4">
        <span className="mr-auto min-w-0 truncate text-sm font-semibold">{draft.signatureContext==="forward"?"Пересылка":draft.signatureContext==="reply"?"Ответ на письмо":"Новое письмо"}</span>
        <button type="button" aria-label={expanded?"Свернуть редактор":"Развернуть редактор"} title={expanded?"Свернуть редактор":"Развернуть редактор"} onClick={()=>setExpanded(v=>!v)} className="rounded p-2 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]">{expanded?<Minimize2 size={17}/>:<Maximize2 size={17}/>}</button>

        <button
          type="button" aria-label="Закрыть редактор" title="Закрыть (Escape)"
          disabled={busy} onClick={()=>void closeEditor()}
          className="rounded p-2 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
        >
          <X size={17} />
        </button>
      </header>

      <fieldset disabled={busy||!!operation} className="min-h-0 flex-1 overflow-y-auto px-4">
        <label className="flex items-center gap-3 py-2 text-xs">От<select className="min-w-0 flex-1 bg-[var(--input)] p-2" value={account} onChange={e=>selectAccount(e.target.value)}><option value="">Выберите аккаунт</option>{accounts.map(a=>{const key=JSON.stringify([a.host,a.port,a.login]);return <option key={key} value={key}>{a.login}</option>;})}</select></label>
        <div className="flex items-center gap-3 border-b border-[var(--border)]">
          <label htmlFor="compose-to" className="w-12 text-xs text-[var(--muted)]">
            Кому
          </label>

          <RecipientInput
            id="compose-to"
            value={draft.to}
            onChange={value => update("to", value)}
            placeholder="mail@example.com"
            className={fieldClass}
          />

          <button
            type="button"
            aria-expanded={showCc||!!draft.cc.trim()} title="Копия" onClick={() => setShowCc(!showCc)}
            className="rounded px-1 py-1 text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
          >
            Cc
          </button>

          <button
            type="button"
            aria-expanded={showBcc||!!draft.bcc.trim()} title="Скрытая копия" onClick={() => setShowBcc(!showBcc)}
            className="rounded px-1 py-1 text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
          >
            Bcc
          </button>
        </div>

        {(showCc||!!draft.cc.trim()) && (
          <div className="flex items-center gap-3 border-b border-[var(--border)]">
            <label htmlFor="compose-cc" className="w-12 text-xs text-[var(--muted)]">
              Копия
            </label>

            <RecipientInput
              id="compose-cc"
              value={draft.cc}
              onChange={value => update("cc", value)}
              className={fieldClass}
            />
          </div>
        )}

        {(showBcc||!!draft.bcc.trim()) && (
          <div className="flex items-center gap-3 border-b border-[var(--border)]">
            <label htmlFor="compose-bcc" className="w-12 text-xs text-[var(--muted)]">
              Bcc
            </label>

            <RecipientInput
              id="compose-bcc"
              value={draft.bcc}
              onChange={value => update("bcc", value)}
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

        <div className="flex flex-wrap items-center gap-1.5 border-y border-[var(--border)] py-1.5">
          <TemplatePicker templates={templates} onInsert={(t,html,text,subject)=>void insertTemplate(t,html,text,subject)} vars={templateVars} disabled={busy||!!operation} compact onManage={onManageTemplates}/>
          <button type="button" onClick={()=>void saveAsTemplate()} className="flex h-7 items-center gap-1 rounded border border-[var(--border)] px-2 text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" title="Сохранить текущий текст как шаблон"><FilePlus2 size={13}/>В шаблон</button>
          <label className="ml-auto flex items-center gap-1 text-[11px] text-[var(--muted)]">Подпись
            <select aria-label="Подпись письма" className="h-7 max-w-44 rounded border border-[var(--border)] bg-[var(--input)] px-1 text-xs text-[var(--text)]" value={draft.signatureId ?? ""} onChange={e=>{revision.current++;setDirty(true);setDraft(prev=>({...prev,signatureId:e.target.value}));}}>
              <option value="">Без подписи</option>
              {signatures.map(s=><option key={s.id} value={s.id}>{s.name}</option>)}
            </select>
          </label>
        </div>
        <HtmlEditor
          html={draft.html ?? textToHtml(draft.body)}
          onChange={updateBody}
          placeholder="Напишите сообщение..."
          minHeightClass={expanded?"min-h-[max(160px,calc(100dvh-380px))]":"min-h-44"}
          ariaLabel="Текст письма"
          disabled={busy||!!operation}
        />
        {selectedSignature && (
          <details className="mt-1 rounded border border-[var(--border)] bg-[var(--surface)] px-3 py-2">
            <summary className="cursor-pointer text-[11px] text-[var(--muted)]">Подпись · {selectedSignature.name} (добавляется при отправке)</summary>
            <div className="text-sm" dangerouslySetInnerHTML={{__html:sanitizeHtml(selectedSignature.bodyHtml) || textToHtml(selectedSignature.bodyText) || "<span class='text-[var(--muted)]'>Пустая подпись</span>"}}/>
          </details>
        )}
        <input ref={fileInput} type="file" multiple hidden onChange={e=>{void addFiles(e.target.files);e.target.value="";}}/>
        {(draft.attachments??[]).length>0&&<div className="mb-2 max-h-24 overflow-auto rounded border border-[var(--border)]">
          {(draft.attachments??[]).map((f,i)=><div key={i} className="flex items-center gap-2 border-b border-[var(--border)] px-2 py-1 text-xs last:border-b-0"><Paperclip size={13} className="shrink-0 text-[var(--muted)]"/><span className="min-w-0 flex-1 truncate" title={f.name}>{f.name}</span><span className="shrink-0 text-[var(--muted)]">{Math.ceil(f.bytes.length/1024)} КБ</span><button type="button" aria-label={"Удалить "+f.name} onClick={()=>{revision.current++;setDirty(true);setDraft(old=>({...old,attachments:old.attachments?.filter((_,j)=>j!==i)}));}} className="rounded p-0.5 text-[var(--muted)] hover:text-[var(--error)]"><X size={13}/></button></div>)}
        </div>}
      </fieldset>
      {notice&&<p role="status" aria-live="polite" className="shrink-0 border-t border-[var(--border)] bg-[var(--surface-raised)] px-4 py-2 text-xs text-[var(--text)]">{notice}</p>}
      <footer className="flex shrink-0 flex-wrap items-center gap-2 border-t border-[var(--border)] bg-[var(--surface)] px-4 py-2">
        <button type="button" disabled={busy||!!operation||!account||!draft.to.trim()} onClick={()=>void send()} className="flex items-center gap-2 rounded-[var(--radius-sm)] bg-[var(--accent)] px-3 py-2 text-sm text-[var(--on-accent)] hover:bg-[var(--accent-hover)] disabled:opacity-50"><Send size={15}/>{busy&&!operation?"Отправка…":"Отправить"}</button>
        <button type="button" disabled={busy||!!operation} onClick={()=>fileInput.current?.click()} title="Прикрепить файлы (до 16 МБ)" aria-label="Прикрепить файлы" className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-2 text-xs hover:bg-[var(--hover)] disabled:opacity-50"><Paperclip size={15}/>{(draft.attachments??[]).length||"Файлы"}</button>
        {operation&&<button type="button" disabled={busy} onClick={()=>void check()} className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-2 text-xs hover:bg-[var(--hover)] disabled:opacity-50">Проверить статус</button>}
        <button type="button" disabled={busy||!!operation}
          onClick={()=>void saveEditor()}
          className="flex items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-2 text-xs text-[var(--text)] hover:bg-[var(--hover)] disabled:opacity-50"
        >
          <Save size={15} />
          Сохранить черновик
        </button>

        <span role="status" aria-live="polite" className="ml-auto text-xs text-[var(--muted)]">
          {operation?"Статус отправки ожидает подтверждения":saveStatus||"Локальный черновик"}
        </span>
      </footer>
    </dialog>
  );
}
