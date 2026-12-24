"use client";

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus, Trash2, Check } from "lucide-react";
import type { Signature } from "./workspaceTypes";
import HtmlEditor from "./HtmlEditor";
import { htmlToText, sanitizeHtml } from "./sanitize";
import { useDialogs } from "./Dialogs";

function blank(account: string, name = "Новая подпись"): Signature {
  return { id: "", account, name, bodyHtml: "", bodyText: "", isDefaultNew: false, isDefaultReply: false, isDefaultForward: false };
}

export default function SignatureSettings({ accountKey, login, onDirtyChange, onRegisterSave }: { accountKey: string; login: string; onDirtyChange?: (dirty: boolean) => void; onRegisterSave?: (handler: (() => Promise<boolean>) | null) => void }) {
  const dialogs = useDialogs();
  const [items, setItems] = useState<Signature[]>([]);
  const [editing, setEditing] = useState<Signature | null>(null);
  const [baseline, setBaseline] = useState("");
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const dirty = !!editing && JSON.stringify(editing) !== baseline;
  // The parent may recreate its callback on every render. Notify only when
  // dirty changes, and clear the registration only on actual unmount.
  const dirtyChangeRef = useRef(onDirtyChange);
  useEffect(() => { dirtyChangeRef.current = onDirtyChange; }, [onDirtyChange]);
  useEffect(() => { dirtyChangeRef.current?.(dirty); }, [dirty]);
  useEffect(() => () => dirtyChangeRef.current?.(false), []);

  async function load(selectFirst = false) {
    try {
      const rows = await invoke<Signature[]>("list_signatures", { account: accountKey });
      setItems(rows);
      if (selectFirst) {
        const first = rows[0] ?? null;
        setEditing(first ? { ...first } : null);
        setBaseline(first ? JSON.stringify(first) : "");
      }
    } catch (e) { setError(String(e)); }
  }
  useEffect(() => {
    setEditing(null); setBaseline(""); setNotice(""); setError("");
    void load(true);
  }, [accountKey]);
  async function save(): Promise<boolean> {
    if (!editing) return true;
    setBusy(true); setError(""); setNotice("");
    try {
      const saved = await invoke<Signature>("save_signature", { signature: { ...editing, account: accountKey } });
      setNotice("Подпись сохранена");
      setEditing(saved);
      setBaseline(JSON.stringify(saved));
      await load();
      return true;
    } catch (e) { setError(String(e)); return false; } finally { setBusy(false); }
  }
  const saveRef = useRef(save);
  saveRef.current = save;
  const registerRef = useRef(onRegisterSave);
  registerRef.current = onRegisterSave;
  useEffect(() => {
    const handler = () => saveRef.current();
    registerRef.current?.(handler);
    return () => registerRef.current?.(null);
  }, []);
  async function guardLeave(title: string, message: string): Promise<boolean> {
    if (!dirty) return true;
    const choice = await dialogs.confirmUnsaved({ title, message, saveLabel: "Сохранить", discardLabel: "Не сохранять", cancelLabel: "Отмена" });
    if (choice === "cancel") return false;
    if (choice === "discard") return true;
    return await save();
  }
  async function selectSignature(item: Signature | null) {
    if (!await guardLeave("Переключить подпись?", "Текущая подпись изменена. Сохранить изменения перед переключением?")) return;
    if (!item) { setEditing(null); setBaseline(""); setNotice(""); setError(""); return; }
    setEditing({ ...item }); setBaseline(JSON.stringify(item)); setNotice(""); setError("");
  }
  async function createSignature(name: string) {
    if (!await guardLeave("Создать новую подпись?", "Текущая подпись изменена. Сохранить изменения перед созданием новой?")) return;
    const next = blank(accountKey, name);
    setEditing(next); setBaseline(JSON.stringify(next)); setNotice(""); setError("");
  }
  async function remove(id: string) {
    if (dirty && !await guardLeave("Удалить подпись?", "Несохранённые изменения подписи будут потеряны.")) return;
    if (!await dialogs.confirm({ title: "Удалить подпись?", message: "Подпись будет удалена из настроек аккаунта.", confirmLabel: "Удалить", danger: true })) return;
    try {
      await invoke("delete_signature", { id });
      setEditing(null); setBaseline(""); setNotice("");
      await load(true);
    } catch (e) { setError(String(e)); }
  }
  function patch(next: Partial<Signature>) { if (editing) setEditing({ ...editing, ...next }); }
  const field = "w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-sm";
  return (
    <div className="mt-3 border-t border-[var(--border)] pt-3">
      <div className="flex flex-wrap items-center gap-2">
        <h4 className="text-sm font-medium">Подписи · {login}</h4>
        <span className="text-[11px] text-[var(--muted)]">HTML и обычный текст, отдельные варианты для письма, ответа и пересылки</span>
        {dirty && <span className="rounded-full bg-[var(--warning-bg)] px-2 py-0.5 text-[11px] text-[var(--warning)]">Не сохранено</span>}
        <div className="ml-auto flex gap-1">
          <button type="button" className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)]" onClick={() => void createSignature("Полная подпись")}><Plus size={12} />Полная</button>
          <button type="button" className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)]" onClick={() => void createSignature("Краткая подпись")}><Plus size={12} />Краткая</button>
        </div>
      </div>
      <div className="mt-2 grid grid-cols-[150px_minmax(0,1fr)] gap-3">
        <div className="max-h-64 overflow-y-auto rounded border border-[var(--border)] p-1">
          {items.length === 0 && <p className="p-2 text-xs text-[var(--muted)]">Подписей пока нет</p>}
          {items.map(item => (
            <button type="button" key={item.id} onClick={() => void selectSignature(item)} className={`mb-0.5 flex w-full items-center gap-1 rounded px-2 py-1.5 text-left text-xs ${editing?.id === item.id ? "bg-[var(--selected)]" : "hover:bg-[var(--hover)]"}`}>
              <span className="min-w-0 flex-1 truncate">{item.name}</span>
              {(item.isDefaultNew || item.isDefaultReply || item.isDefaultForward) && <Check size={12} className="shrink-0 text-[var(--success)]" />}
            </button>
          ))}
        </div>
        <div className="min-w-0">
          {editing ? (
            <div className="space-y-2">
              <label className="block text-xs">Название<input className={field} value={editing.name} onChange={e => patch({ name: e.target.value })} /></label>
              <div className="text-xs text-[var(--muted)]">HTML-содержимое (поддерживаются ссылки, контакты, изображения)</div>
              <HtmlEditor html={editing.bodyHtml} onChange={(html, text) => patch({ bodyHtml: html, bodyText: text || htmlToText(html) })} minHeightClass="min-h-24" compact ariaLabel="Подпись HTML" />
              <details className="text-xs text-[var(--muted)]"><summary className="cursor-pointer">Обычный текст подписи</summary><textarea rows={3} className={field + " mt-1 resize-y"} value={editing.bodyText} onChange={e => patch({ bodyText: e.target.value })} /></details>
              <div className="text-xs text-[var(--muted)]">Предпросмотр</div>
              <div className="max-h-32 overflow-auto rounded border border-[var(--border)] bg-[var(--surface)] p-2 text-sm" dangerouslySetInnerHTML={{ __html: sanitizeHtml(editing.bodyHtml) || `<span class="text-[var(--muted)]">Пустая подпись</span>` }} />
              <div className="flex flex-wrap gap-3 text-xs">
                <label className="flex items-center gap-1"><input type="checkbox" checked={editing.isDefaultNew} onChange={e => patch({ isDefaultNew: e.target.checked })} />Новое письмо</label>
                <label className="flex items-center gap-1"><input type="checkbox" checked={editing.isDefaultReply} onChange={e => patch({ isDefaultReply: e.target.checked })} />Ответ</label>
                <label className="flex items-center gap-1"><input type="checkbox" checked={editing.isDefaultForward} onChange={e => patch({ isDefaultForward: e.target.checked })} />Пересылка</label>
              </div>
              <div className="flex flex-wrap gap-2">
                <button type="button" disabled={busy || !editing.name.trim()} onClick={() => void save()} className="rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)] disabled:opacity-50">Сохранить подпись</button>
                {editing.id && <button type="button" disabled={busy} onClick={() => void remove(editing.id)} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 text-xs text-[var(--error)] disabled:opacity-50"><Trash2 size={12} />Удалить</button>}
              </div>
            </div>
          ) : <p className="text-xs text-[var(--muted)]">Выберите подпись или создайте новую</p>}
        </div>
      </div>
      {notice && <p role="status" className="mt-2 text-xs text-[var(--success)]">{notice}</p>}
      {error && <p role="alert" className="mt-2 text-xs text-[var(--error)]">{error}</p>}
    </div>
  );
}
