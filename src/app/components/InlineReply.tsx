"use client";

import { useCallback, useMemo, useRef, useState } from "react";
import { useEffect } from "react";
import { Paperclip, Send, X, Save, Maximize2, Type, Settings2, LoaderCircle, Sparkles } from "lucide-react";
import HtmlEditor from "./HtmlEditor";
import RecipientInput from "./RecipientInput";
import TemplatePicker from "./TemplatePicker";
import type { Draft } from "./ComposeModal";
import type { MailTemplate, Signature } from "./workspaceTypes";
import { sanitizeHtml, textToHtml } from "./sanitize";

interface InlineReplyProps {
  draft: Draft;
  accounts: { host: string; port: number; login: string }[];
  account: string;
  signatures: Signature[];
  templates: MailTemplate[];
  disabled: boolean;
  saving: boolean;
  status: string;
  error: string;
  onUpdate: (key: keyof Draft, value: string) => void;
  onUpdateBody: (html: string, text: string) => void;
  onSend: () => void;
  onSave: () => void;
  onClose: () => void;
  onExpand: () => void;
  onAccountChange: (account: string) => void;
  onSignatureChange: (signatureId: string) => void;
  onTemplate: (template: MailTemplate, html: string, text: string, subject: string) => void;
  onManageTemplates: () => void;
  aiEnabled?: boolean;
  aiBusy?: boolean;
  onAiDraft?: () => void;
  onAiEdit?: (instruction: string) => void;
  onAddFiles: (files: FileList | File[]) => void;
  onRemoveAttachment: (index: number) => void;
}

const actionClass =
  "flex h-8 w-8 shrink-0 items-center justify-center rounded text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:opacity-40";
const activeActionClass = "bg-[var(--selected)] text-[var(--text)]";

export default function InlineReply({
  draft,
  accounts,
  account,
  signatures,
  templates,
  disabled,
  saving,
  status,
  error,
  onUpdate,
  onUpdateBody,
  onSend,
  onSave,
  onClose,
  onExpand,
  onAccountChange,
  onSignatureChange,
  onTemplate,
  onManageTemplates,
  aiEnabled = false,
  aiBusy = false,
  onAiDraft,
  onAiEdit,
  onAddFiles,
  onRemoveAttachment,
}: InlineReplyProps) {
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [formatOpen, setFormatOpen] = useState(false);
  const [aiEditOpen, setAiEditOpen] = useState(false);
  const [aiInstruction, setAiInstruction] = useState("");
  const [dragOver, setDragOver] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);
  const dragCounter = useRef(0);

  useEffect(() => {
    setDetailsOpen(false);
    setFormatOpen(false);
    setAiEditOpen(false);
    setAiInstruction("");
    setDragOver(false);
    dragCounter.current = 0;
  }, [draft.id]);

  const htmlText = useMemo(
    () => sanitizeHtml(draft.html ?? "").replace(/<[^>]*>/g, "").trim(),
    [draft.html],
  );
  const hasBody = Boolean(draft.body.trim() || htmlText || draft.attachments?.length);
  const canSend = Boolean(account && draft.to.trim() && hasBody);
  const busy = disabled || saving;
  const templateVars = useMemo(() => {
    const first = draft.to.split(/[;,]/)[0]?.trim() ?? "";
    const match = first.match(/^([^<]+)<[^>]+>$/);
    return {
      recipient_name: match ? match[1].trim() : undefined,
      recipient_email: first || undefined,
      sender_name: undefined,
      organization: undefined,
      current_date: new Date().toLocaleDateString("ru-RU"),
    };
  }, [draft.to]);

  const hasFiles = useCallback((event: React.DragEvent) => Array.from(event.dataTransfer.types ?? []).includes("Files"), []);
  const selectedSignature = useMemo(
    () => signatures.find(signature => signature.id === draft.signatureId),
    [signatures, draft.signatureId],
  );
  const onDragEnter = useCallback((event: React.DragEvent<HTMLDivElement>) => {
    if (busy || !hasFiles(event)) return;
    event.preventDefault();
    event.stopPropagation();
    dragCounter.current += 1;
    setDragOver(true);
  }, [busy, hasFiles]);
  const onDragOver = useCallback((event: React.DragEvent<HTMLDivElement>) => {
    if (busy || !hasFiles(event)) return;
    event.preventDefault();
    event.stopPropagation();
    event.dataTransfer.dropEffect = "copy";
  }, [busy, hasFiles]);
  const onDragLeave = useCallback((event: React.DragEvent<HTMLDivElement>) => {
    if (busy || !hasFiles(event)) return;
    event.preventDefault();
    event.stopPropagation();
    dragCounter.current = Math.max(0, dragCounter.current - 1);
    if (dragCounter.current === 0) setDragOver(false);
  }, [busy, hasFiles]);
  const onDrop = useCallback((event: React.DragEvent<HTMLDivElement>) => {
    if (busy || !hasFiles(event)) return;
    event.preventDefault();
    event.stopPropagation();
    dragCounter.current = 0;
    setDragOver(false);
    if (event.dataTransfer.files?.length) onAddFiles(event.dataTransfer.files);
  }, [busy, hasFiles, onAddFiles]);

  return (
    <div
      className={`relative flex flex-col gap-2 rounded-[var(--radius-md)] border bg-[var(--surface)] p-2 transition-colors ${dragOver ? "border-[var(--accent)] ring-1 ring-[var(--accent)]" : "border-[var(--border)]"}`}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
    >
      {dragOver && <div className="pointer-events-none absolute inset-0 z-20 flex items-center justify-center rounded-[var(--radius-md)] bg-[var(--accent-soft)] text-xs font-medium text-[var(--accent)]">Отпустите файлы, чтобы прикрепить</div>}
      <div className="flex min-w-0 items-center gap-2">
        <label htmlFor="inline-to" className="shrink-0 text-xs text-[var(--muted)]">Кому</label>
        <RecipientInput
          id="inline-to"
          className="min-w-0 flex-1 rounded bg-[var(--input)] px-2 py-1 text-sm"
          value={draft.to}
          onChange={value => onUpdate("to", value)}
          disabled={busy}
        />
        <button
          type="button"
          aria-label="Закрыть черновик"
          title="Закрыть"
          disabled={busy}
          onClick={onClose}
          className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:opacity-40"
        >
          <X size={15} />
        </button>
      </div>

      {detailsOpen && <div className="flex flex-col gap-1.5 rounded border border-[var(--border)] bg-[var(--input)] p-2 text-xs">
        <label className="flex items-center gap-2">От
          <select className="min-w-0 flex-1 rounded bg-[var(--surface)] p-1 text-[var(--text)]" value={account} disabled={busy} onChange={e => onAccountChange(e.target.value)}>
            <option value="">Выберите аккаунт</option>
            {accounts.map(item => {
              const key = JSON.stringify([item.host, item.port, item.login]);
              return <option key={key} value={key}>{item.login}</option>;
            })}
          </select>
        </label>
        <div className="flex min-w-0 items-center gap-2">
          <span className="w-14 shrink-0 text-[var(--muted)]">Копия</span>
          <RecipientInput id="inline-cc" className="min-w-0 flex-1 rounded bg-[var(--surface)] px-2 py-1 text-xs" value={draft.cc} onChange={value => onUpdate("cc", value)} disabled={busy} />
        </div>
        <div className="flex min-w-0 items-center gap-2">
          <span className="w-14 shrink-0 text-[var(--muted)]">Скрытая</span>
          <RecipientInput id="inline-bcc" className="min-w-0 flex-1 rounded bg-[var(--surface)] px-2 py-1 text-xs" value={draft.bcc} onChange={value => onUpdate("bcc", value)} disabled={busy} />
        </div>
        <label className="flex items-center gap-2">Тема
          <input className="min-w-0 flex-1 rounded bg-[var(--surface)] px-2 py-1 text-xs text-[var(--text)]" value={draft.subject} disabled={busy} onChange={e => onUpdate("subject", e.target.value)} />
        </label>
        {signatures.length > 0 && <label className="flex items-center gap-2">Подпись
          <select aria-label="Подпись ответа" disabled={busy} className="min-w-0 flex-1 rounded bg-[var(--surface)] px-1 py-1 text-xs text-[var(--text)]" value={draft.signatureId ?? ""} onChange={e => onSignatureChange(e.target.value)}>
            <option value="">Без подписи</option>
            {signatures.map(signature => <option key={signature.id} value={signature.id}>{signature.name}</option>)}
          </select>
        </label>}
        {selectedSignature && <div className="rounded border border-dashed border-[var(--border)] bg-[var(--surface)] px-2 py-1.5">
          <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">Подпись · {selectedSignature.name} (добавляется при отправке)</div>
          <div className="text-xs [overflow-wrap:anywhere]" dangerouslySetInnerHTML={{__html:sanitizeHtml(selectedSignature.bodyHtml) || selectedSignature.bodyText.replace(/\n/g,"<br>") || "<span class='text-[var(--muted)]'>Пустая подпись</span>"}}/>
        </div>}
        <button type="button" disabled={busy} onClick={onExpand} className="flex items-center gap-1 self-start text-xs text-[var(--accent)] disabled:opacity-40">
          <Maximize2 size={13} />Развернуть в полном редакторе
        </button>
      </div>}

      <HtmlEditor
        html={draft.html ?? textToHtml(draft.body)}
        onChange={onUpdateBody}
        placeholder="Напишите ответ…"
        minHeightClass="min-h-[4.5rem]"
        ariaLabel="Текст ответа"
        disabled={busy}
        compact
        toolbarOpen={formatOpen}
      />

      {(draft.attachments ?? []).length > 0 && <div className="max-h-28 overflow-y-auto rounded border border-[var(--border)]">
        {(draft.attachments ?? []).map((file, index) => (
          <div key={file.name + index} className="flex items-center gap-2 border-b border-[var(--border)] px-2 py-1 text-xs last:border-b-0">
            <Paperclip size={13} className="shrink-0 text-[var(--muted)]" />
            <span className="min-w-0 flex-1 truncate" title={file.name}>{file.name}</span>
            <span className="shrink-0 text-[var(--muted)]">{Math.ceil(file.bytes.length / 1024)} КБ</span>
            <button type="button" aria-label={`Удалить ${file.name}`} disabled={busy} onClick={() => onRemoveAttachment(index)} className="rounded p-0.5 text-[var(--muted)] hover:text-[var(--error)] disabled:opacity-40"><X size={13} /></button>
          </div>
        ))}
      </div>}

      {aiEnabled && onAiEdit && aiEditOpen && <div className="flex flex-wrap items-center gap-1.5 rounded border border-[var(--border)] bg-[var(--input)] p-1.5 text-xs">
        <input aria-label="Инструкция для AI-редактирования" className="min-w-40 flex-1 bg-transparent text-[var(--text)] outline-none" placeholder="Как отредактировать текст (например, сократить)" value={aiInstruction} disabled={busy || aiBusy} onChange={event => setAiInstruction(event.target.value)} onKeyDown={event => { if (event.key === "Enter" && aiInstruction.trim() && !busy && !aiBusy) { onAiEdit(aiInstruction); setAiEditOpen(false); setAiInstruction(""); } }} />
        <button type="button" disabled={busy || aiBusy || !aiInstruction.trim()} onClick={() => { onAiEdit(aiInstruction); setAiEditOpen(false); setAiInstruction(""); }} className="rounded border border-[var(--border)] px-2 py-1 disabled:opacity-40">{aiBusy ? "…" : "Применить"}</button>
      </div>}
      <div className="flex flex-wrap items-center gap-1.5">
        <input ref={fileRef} type="file" multiple hidden onChange={e => { if (e.target.files?.length) onAddFiles(e.target.files); e.target.value = ""; }} />
        <button type="button" disabled={busy} onClick={() => fileRef.current?.click()} className={actionClass} title="Прикрепить файл" aria-label="Прикрепить файл">
          <Paperclip size={17} />
        </button>
        {aiEnabled && onAiDraft && <button type="button" disabled={busy || aiBusy} onClick={onAiDraft} className={actionClass} title="AI-черновик (требует проверки)" aria-label="AI-черновик">
          <Sparkles size={17} className={aiBusy ? "animate-pulse" : ""} />
        </button>}
        {aiEnabled && onAiEdit && <button type="button" disabled={busy || aiBusy} aria-expanded={aiEditOpen} onClick={() => setAiEditOpen(value => !value)} className={actionClass + " px-1.5 text-[10px]"} title="AI-редактировать текст" aria-label="AI-редактировать текст">AI-ред.</button>}
        <TemplatePicker
          templates={templates}
          disabled={busy}
          compact
          iconOnly
          onManage={onManageTemplates}
          vars={templateVars}
          onInsert={(template, html, text, subject) => onTemplate(template, html, text, subject)}
        />
        <button type="button" disabled={busy} aria-pressed={formatOpen} aria-label="Форматирование текста" title="Форматирование" onClick={() => setFormatOpen(value => !value)} className={`${actionClass} ${formatOpen ? activeActionClass : ""}`}>
          <Type size={17} />
        </button>
        <button type="button" disabled={busy} aria-expanded={detailsOpen} onClick={() => setDetailsOpen(value => !value)} className={`${actionClass} ${detailsOpen ? activeActionClass : ""}`} title="Отправитель, копии и подпись" aria-label="Параметры ответа">
          <Settings2 size={17} />
        </button>
        <span className="ml-auto flex items-center gap-1.5">
          <button type="button" disabled={busy || !hasBody} onClick={onSave} className={actionClass} title="Сохранить черновик" aria-label="Сохранить черновик">
            {saving ? <LoaderCircle size={17} className="animate-spin" /> : <Save size={17} />}
          </button>
          <button type="button" disabled={busy || !canSend} onClick={onSend} title="Отправить" aria-label="Отправить" className="flex h-8 w-9 items-center justify-center rounded bg-[var(--accent)] text-[var(--on-accent)] hover:bg-[var(--accent-hover)] disabled:opacity-50">
            <Send size={17} />
          </button>
        </span>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
        <span role="status" aria-live="polite" className="text-[var(--muted)]">{status || "Локальный черновик"}</span>
        {error && <span role="alert" className="text-[var(--error)]">{error}</span>}
        <span className="text-[11px] text-[var(--muted)]">До 16 МБ · можно перетащить файлы в редактор</span>
      </div>
    </div>
  );
}
