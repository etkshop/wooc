"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { X, Plus, Star, Search } from "lucide-react";
import type { MailTemplate } from "./workspaceTypes";
import HtmlEditor from "./HtmlEditor";
import { htmlToText, sanitizeHtml } from "./sanitize";
import { useDialogs } from "./Dialogs";

function blank(): MailTemplate {
  return { id: "", name: "", subject: "", bodyText: "", bodyHtml: "", category: "", favorite: false };
}

export function TemplatesPanel({ onChanged, onDirtyChange, onRegisterSave }: { onChanged?: () => void; onDirtyChange?: (dirty: boolean) => void; onRegisterSave?: (handler: (() => Promise<boolean>) | null) => void }) {
  const dialogs = useDialogs();
  const [items, setItems] = useState<MailTemplate[]>([]);
  const [editing, setEditing] = useState<MailTemplate | null>(null);
  const [baseline, setBaseline] = useState("");
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);

  async function load() {
    try { setItems(await invoke<MailTemplate[]>("list_templates")); } catch (e) { setError(String(e)); }
  }
  useEffect(() => { void load(); setError(""); setNotice(""); }, []);
  const dirty = !!editing && JSON.stringify(editing) !== baseline;
  const dirtyRef = useRef(onDirtyChange);
  dirtyRef.current = onDirtyChange;
  useEffect(() => { dirtyRef.current?.(dirty); }, [dirty]);
  useEffect(() => () => { dirtyRef.current?.(false); }, []);
  const categories = useMemo(() => Array.from(new Set(items.map(i => i.category).filter(Boolean))), [items]);
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return items.filter(t => {
      if (category && t.category !== category) return false;
      if (!q) return true;
      return [t.name, t.category, t.subject, t.bodyText].some(v => v.toLowerCase().includes(q));
    });
  }, [items, query, category]);

  async function save(): Promise<MailTemplate | null> {
    if (!editing) return null;
    setBusy(true); setError(""); setNotice("");
    try {
      const saved = await invoke<MailTemplate>("save_template", { template: { ...editing, bodyText: editing.bodyText || htmlToText(editing.bodyHtml) } });
      setEditing(saved); setBaseline(JSON.stringify(saved)); setNotice("Шаблон сохранён"); await load(); onChanged?.();
      return saved;
    } catch (e) { setError(String(e)); return null; } finally { setBusy(false); }
  }
  const saveRef = useRef(save);
  saveRef.current = save;
  const registerRef = useRef(onRegisterSave);
  registerRef.current = onRegisterSave;
  useEffect(() => {
    const handler = async () => (await saveRef.current()) !== null;
    registerRef.current?.(handler);
    return () => registerRef.current?.(null);
  }, []);
  async function guardLeave(title: string, message: string): Promise<boolean> {
    if (!dirty) return true;
    const choice = await dialogs.confirmUnsaved({ title, message, saveLabel: "Сохранить", discardLabel: "Не сохранять", cancelLabel: "Отмена" });
    if (choice === "cancel") return false;
    if (choice === "discard") return true;
    return (await save()) !== null;
  }
  async function toggleFavorite(t: MailTemplate) {
    let base = t;
    if (editing?.id === t.id && dirty) {
      const choice = await dialogs.confirmUnsaved({ title: "Изменить избранное?", message: "Текущий шаблон изменён. Сохранить изменения перед изменением избранного?", saveLabel: "Сохранить", discardLabel: "Не сохранять", cancelLabel: "Отмена" });
      if (choice === "cancel") return;
      if (choice === "save") { const saved = await save(); if (!saved) return; base = saved; }
    }
    try {
      const toggled = await invoke<MailTemplate>("save_template", { template: { ...base, favorite: !base.favorite } });
      if (editing?.id === toggled.id) { setEditing(toggled); setBaseline(JSON.stringify(toggled)); }
      await load(); onChanged?.();
    } catch (e) { setError(String(e)); }
  }
  async function selectTemplate(next: MailTemplate) {
    if (!await guardLeave("Переключить шаблон?", "Текущий шаблон изменён. Сохранить изменения перед переключением?")) return;
    setEditing({ ...next }); setBaseline(JSON.stringify(next)); setNotice(""); setError("");
  }
  async function createTemplate() {
    if (!await guardLeave("Создать новый шаблон?", "Текущий шаблон изменён. Сохранить изменения перед созданием нового?")) return;
    const next = blank(); setEditing(next); setBaseline(JSON.stringify(next)); setNotice(""); setError("");
  }
  function patch(next: Partial<MailTemplate>) { if (editing) setEditing({ ...editing, ...next }); }
  const field = "w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-sm";
  return (
    <div className="flex min-h-0 flex-col">
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <h3 className="text-lg font-semibold">Шаблоны и быстрые ответы</h3>
        <span className="text-xs text-[var(--muted)]">Переменные: {"{{recipient_name}}"}, {"{{sender_name}}"}, {"{{organization}}"}, {"{{current_date}}"}</span>
        {dirty && <span className="rounded-full bg-[var(--warning-bg)] px-2 py-0.5 text-[11px] text-[var(--warning)]">Не сохранено</span>}
      </div>
      <div className="grid min-h-[420px] grid-cols-1 gap-3 md:grid-cols-[260px_minmax(0,1fr)]">
        <div className="flex min-h-0 flex-col rounded-[var(--radius-md)] border border-[var(--border)] p-3">
          <button type="button" onClick={() => void createTemplate()} className="mb-2 flex items-center justify-center gap-1 rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)]"><Plus size={13} />Новый шаблон</button>
          <div className="mb-2 flex items-center gap-1 rounded border border-[var(--border)] bg-[var(--surface)] px-2">
            <Search size={13} className="text-[var(--muted)]" />
            <input value={query} onChange={e => setQuery(e.target.value)} placeholder="Поиск шаблонов…" className="h-7 min-w-0 flex-1 bg-transparent text-xs" />
          </div>
          <div className="mb-2 flex flex-wrap gap-1">
            <button type="button" onClick={() => setCategory("")} className={`rounded px-1.5 py-0.5 text-[11px] ${!category ? "bg-[var(--selected)]" : "text-[var(--muted)]"}`}>Все</button>
            {categories.map(c => <button type="button" key={c} onClick={() => setCategory(c)} className={`rounded px-1.5 py-0.5 text-[11px] ${category === c ? "bg-[var(--selected)]" : "text-[var(--muted)]"}`}>{c}</button>)}
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">
            {filtered.map(t => (
              <div key={t.id} className={`mb-0.5 flex items-center gap-1 rounded px-1 ${editing?.id === t.id ? "bg-[var(--selected)]" : "hover:bg-[var(--hover)]"}`}>
                <button type="button" className="min-w-0 flex-1 py-1.5 text-left text-xs" onClick={() => void selectTemplate(t)}>
                  <span className="block truncate">{t.favorite ? "★ " : ""}{t.name}</span>
                  <span className="block truncate text-[10px] text-[var(--muted)]">{t.category || "Без категории"}{t.subject ? ` · ${t.subject}` : ""}</span>
                </button>
                <button type="button" title={t.favorite ? "Убрать из избранного" : "В избранное"} aria-label={t.favorite ? "Убрать из избранного" : "В избранное"} onClick={() => void toggleFavorite(t)} className={`p-1 ${t.favorite ? "text-[var(--warning)]" : "text-[var(--muted)]"}`}><Star size={12} fill={t.favorite ? "currentColor" : "none"} /></button>
              </div>
            ))}
            {filtered.length === 0 && <p className="p-3 text-center text-xs text-[var(--muted)]">Шаблонов нет</p>}
          </div>
        </div>
        <div className="min-h-0 overflow-y-auto rounded-[var(--radius-md)] border border-[var(--border)] p-4">
          {editing ? (
            <div className="space-y-2">
              <div className="grid grid-cols-2 gap-2">
                <label className="text-xs">Название<input className={field} value={editing.name} onChange={e => patch({ name: e.target.value })} /></label>
                <label className="text-xs">Категория<input className={field} list="template-categories" value={editing.category} onChange={e => patch({ category: e.target.value })} placeholder="Например, Быстрый ответ" /><datalist id="template-categories">{categories.map(c => <option key={c} value={c} />)}</datalist></label>
              </div>
              <label className="block text-xs">Тема (необязательно)<input className={field} value={editing.subject} onChange={e => patch({ subject: e.target.value })} /></label>
              <label className="flex items-center gap-2 text-xs"><input type="checkbox" checked={editing.favorite} onChange={e => patch({ favorite: e.target.checked })} />Избранный шаблон</label>
              <div className="text-xs text-[var(--muted)]">Содержимое</div>
              <HtmlEditor html={editing.bodyHtml} onChange={(html, text) => patch({ bodyHtml: html, bodyText: text })} minHeightClass="min-h-40" ariaLabel="Содержимое шаблона" />
              <details className="text-xs text-[var(--muted)]"><summary className="cursor-pointer">Обычный текст</summary><textarea rows={4} className={field + " mt-1 resize-y"} value={editing.bodyText} onChange={e => patch({ bodyText: e.target.value })} /></details>
              <div className="text-xs text-[var(--muted)]">Предпросмотр</div>
              <div className="max-h-40 overflow-auto rounded border border-[var(--border)] bg-[var(--surface)] p-2 text-sm" dangerouslySetInnerHTML={{ __html: sanitizeHtml(editing.bodyHtml) || "<span class='text-[var(--muted)]'>Пусто</span>" }} />
              <div className="flex gap-2">
                <button type="button" disabled={busy || !editing.name.trim()} onClick={() => void save()} className="rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)] disabled:opacity-50">{busy ? "Сохранение…" : "Сохранить шаблон"}</button>
                {notice && <span role="status" className="text-xs text-[var(--success)]">{notice}</span>}
              </div>
            </div>
          ) : <p className="text-sm text-[var(--muted)]">Выберите шаблон или создайте новый. Шаблон вставляется только по явному действию и никогда не отправляется автоматически.</p>}
          {error && <p role="alert" className="mt-2 text-xs text-[var(--error)]">{error}</p>}
        </div>
      </div>
    </div>
  );
}

export default function TemplatesModal({ open, onClose, onChanged }: { open: boolean; onClose: () => void; onChanged?: () => void }) {
  const dialogs = useDialogs();
  const ref = useRef<HTMLDialogElement>(null);
  const [dirty, setDirty] = useState(false);
  const saveRef = useRef<(() => Promise<boolean>) | null>(null);
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    else if (!open && dialog.open) dialog.close();
  }, [open]);
  useEffect(() => { saveRef.current = null; }, []);
  const requestClose = async () => {
    if (dirty) {
      const choice = await dialogs.confirmUnsaved({ title: "Закрыть шаблоны?", message: "Есть несохранённые изменения шаблона.", saveLabel: "Сохранить", discardLabel: "Не сохранять", cancelLabel: "Отмена" });
      if (choice === "cancel") return;
      if (choice === "save" && saveRef.current && !await saveRef.current()) return;
    }
    onClose();
  };
  if (!open) return null;
  return (
    <dialog ref={ref} aria-label="Шаблоны и быстрые ответы" onCancel={e => { e.preventDefault(); void requestClose(); }} className="m-auto flex h-[min(720px,calc(100dvh-32px))] w-[min(920px,calc(100vw-32px))] flex-col overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--input)] p-0 text-[var(--text)] shadow-2xl backdrop:bg-black/60">
      <header className="flex shrink-0 items-center gap-3 border-b border-[var(--border)] px-4 py-3">
        <span className="font-semibold">Шаблоны и быстрые ответы</span>
        <button type="button" className="ml-auto rounded p-1 hover:bg-[var(--hover)]" onClick={() => void requestClose()} aria-label="Закрыть"><X size={18} /></button>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto p-4"><TemplatesPanel onChanged={onChanged} onDirtyChange={setDirty} onRegisterSave={handler => { saveRef.current = handler; }} /></div>
    </dialog>
  );
}
