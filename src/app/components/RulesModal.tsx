"use client";

import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus, X, Play, Eye, Trash2, ArrowUp, ArrowDown } from "lucide-react";
import type { Label, MailRule, RuleAction, RuleCondition } from "./workspaceTypes";

const FIELDS: [string, string][] = [
  ["sender", "Отправитель (имя/адрес)"],
  ["sender_email", "Email отправителя"],
  ["sender_domain", "Домен отправителя"],
  ["recipient", "Получатель"],
  ["subject", "Тема"],
  ["body", "Содержимое письма"],
  ["has_attachment", "Есть вложение (true/false)"],
  ["attachment_name", "Название вложения"],
  ["attachment_ext", "Расширение вложения"],
  ["account", "Аккаунт"],
  ["folder", "Папка"],
];

const OPERATORS: [string, string][] = [
  ["contains", "содержит"],
  ["not_contains", "не содержит"],
  ["equals", "равно"],
  ["not_equals", "не равно"],
  ["starts_with", "начинается с"],
  ["ends_with", "заканчивается на"],
];

const ACTIONS: [string, string][] = [
  ["move", "Переместить в папку"],
  ["label", "Назначить метку"],
  ["read", "Отметить прочитанным"],
  ["unread", "Отметить непрочитанным"],
  ["star", "Отметить важным"],
  ["unstar", "Снять важность"],
];

function blankRule(): MailRule {
  return {
    name: "",
    enabled: true,
    priority: 100,
    stop: false,
    matchMode: "all",
    conditions: [{ field: "sender_email", operator: "contains", value: "" }],
    actions: [{ type: "label", value: "" }],
  };
}

interface Props {
  open: boolean;
  onClose: () => void;
  labels: Label[];
  folders: string[];
  selectedIds?: number[];
  onChanged?: () => void;
}

const field = "w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-xs text-[var(--text)]";

export default function RulesModal({ open, onClose, labels, folders, selectedIds = [], onChanged }: Props) {
  const [rules, setRules] = useState<MailRule[]>([]);
  const [editing, setEditing] = useState<MailRule | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [preview, setPreview] = useState<{ matches: { subject: string; sender: string; address: string }[]; total_matches: number; pending_body: number } | null>(null);

  async function load() {
    try {
      const rows = await invoke<MailRule[]>("list_rules");
      setRules(rows);
      if (!editing && rows[0]) setEditing(rows[0]);
    } catch (e) { setError(String(e)); }
  }
  useEffect(() => { if (open) { setError(""); setNotice(""); setPreview(null); void load(); } }, [open]);

  const sorted = useMemo(() => [...rules].sort((a, b) => a.priority - b.priority || (a.id ?? 0) - (b.id ?? 0)), [rules]);
  const patch = (next: Partial<MailRule>) => { if (editing) setEditing({ ...editing, ...next }); };
  const setCondition = (index: number, next: Partial<RuleCondition>) => {
    if (!editing) return;
    patch({ conditions: editing.conditions.map((c, i) => i === index ? { ...c, ...next } : c) });
  };
  const setAction = (index: number, next: Partial<RuleAction>) => {
    if (!editing) return;
    patch({ actions: editing.actions.map((a, i) => i === index ? { ...a, ...next } : a) });
  };

  async function save() {
    if (!editing) return;
    setBusy(true); setError(""); setNotice("");
    try {
      const saved = await invoke<MailRule>("save_rule", { rule: editing });
      setEditing(saved); setNotice("Правило сохранено");
      await load(); onChanged?.();
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  }
  async function remove(id?: number) {
    if (id === undefined || !window.confirm("Удалить правило? Письма не изменятся.")) return;
    try {
      await invoke("delete_rule", { id });
      setEditing(null); await load(); onChanged?.();
    } catch (e) { setError(String(e)); }
  }
  async function shift(rule: MailRule, delta: number) {
    if (rule.id === undefined) return;
    try {
      await invoke("save_rule", { rule: { ...rule, priority: rule.priority + delta } });
      await load();
    } catch (e) { setError(String(e)); }
  }
  async function runPreview() {
    if (!editing) return;
    setBusy(true); setError(""); setPreview(null);
    try { setPreview(await invoke("preview_rule", { rule: editing, limit: 30 })); }
    catch (e) { setError(String(e)); } finally { setBusy(false); }
  }
  async function runApply() {
    if (!editing?.id) return;
    const mailIds = selectedIds.length > 0 ? selectedIds : undefined;
    const scope = mailIds ? `к выбранным письмам (${mailIds.length})` : "к последним письмам";
    if (!window.confirm(`Применить выбранное правило ${scope}? Удаление и архивирование не выполняются.`)) return;
    setBusy(true); setError(""); setNotice("");
    try {
      const result = await invoke<{ applied: number; pending_body: number }>("apply_rules", { ruleIds: [editing.id], mailIds });
      setNotice(`Совпадений обработано: ${result.applied}. Ожидают загрузки текста: ${result.pending_body}.`);
      onChanged?.();
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  }

  if (!open) return null;
  return (
    <dialog open className="fixed inset-0 z-[80] m-auto flex h-[min(740px,calc(100dvh-32px))] w-[min(980px,calc(100vw-32px))] flex-col rounded-2xl border border-[var(--border)] bg-[var(--input)] p-0 text-[var(--text)] shadow-2xl backdrop:bg-black/60">
      <header className="flex items-center gap-3 border-b border-[var(--border)] px-4 py-3">
        <span className="font-semibold">Правила автоматической сортировки</span>
        <span className="hidden truncate text-[11px] text-[var(--muted)] sm:inline">Локальный движок · удаление и архивирование запрещены · архив не обрабатывается массово</span>
        <button type="button" className="ml-auto rounded p-1 hover:bg-[var(--hover)]" onClick={onClose} aria-label="Закрыть"><X size={18} /></button>
      </header>
      <div className="grid min-h-0 flex-1 grid-cols-[260px_minmax(0,1fr)]">
        <div className="flex min-h-0 flex-col border-r border-[var(--border)] p-3">
          <button type="button" onClick={() => { setEditing(blankRule()); setPreview(null); setNotice(""); setError(""); }} className="mb-2 flex items-center justify-center gap-1 rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-white"><Plus size={13} />Новое правило</button>
          <div className="min-h-0 flex-1 space-y-1 overflow-y-auto">
            {sorted.map(r => (
              <div key={r.id} className={`flex items-center gap-1 rounded px-1 ${editing?.id === r.id ? "bg-[var(--selected)]" : "hover:bg-[var(--hover)]"}`}>
                <button type="button" onClick={() => { setEditing({ ...r, conditions: [...r.conditions], actions: [...r.actions] }); setPreview(null); setError(""); setNotice(""); }} className="min-w-0 flex-1 py-1.5 text-left text-xs">
                  <span className="block truncate">{r.enabled ? "" : "○ "}{r.name}</span>
                  <span className="block text-[10px] text-[var(--muted)]">Приоритет {r.priority}{r.stop ? " · стоп" : ""}</span>
                </button>
                <button type="button" title="Выше приоритетом" onClick={() => void shift(r, -10)} className="p-1 text-[var(--muted)]"><ArrowUp size={12} /></button>
                <button type="button" title="Ниже приоритетом" onClick={() => void shift(r, 10)} className="p-1 text-[var(--muted)]"><ArrowDown size={12} /></button>
                <button type="button" disabled={r.id === undefined} title={r.enabled ? "Отключить" : "Включить"} onClick={async () => { await invoke("save_rule", { rule: { ...r, enabled: !r.enabled, conditions: r.conditions, actions: r.actions } }); await load(); }} className="p-1 text-[10px] text-[var(--muted)]">{r.enabled ? "Вкл" : "Выкл"}</button>
              </div>
            ))}
            {sorted.length === 0 && <p className="p-2 text-xs text-[var(--muted)]">Правил пока нет</p>}
          </div>
        </div>
        <div className="min-h-0 overflow-y-auto p-4">
          {editing ? (
            <div className="space-y-3">
              <div className="grid grid-cols-[minmax(0,1fr)_90px_90px] gap-2">
                <label className="text-xs">Название<input className={field} value={editing.name} onChange={e => patch({ name: e.target.value })} /></label>
                <label className="text-xs">Приоритет<input type="number" className={field} value={editing.priority} onChange={e => patch({ priority: Number(e.target.value) || 0 })} /></label>
                <label className="text-xs">Режим<select className={field} value={editing.matchMode} onChange={e => patch({ matchMode: e.target.value as "all" | "any" })}><option value="all">Все (AND)</option><option value="any">Любое (OR)</option></select></label>
              </div>
              <div className="flex flex-wrap gap-4 text-xs">
                <label className="flex items-center gap-1"><input type="checkbox" checked={editing.enabled} onChange={e => patch({ enabled: e.target.checked })} />Включено</label>
                <label className="flex items-center gap-1"><input type="checkbox" checked={editing.stop} onChange={e => patch({ stop: e.target.checked })} />Остановить дальнейшую обработку при совпадении</label>
              </div>
              <section>
                <div className="mb-1 flex items-center gap-2 text-xs font-medium">Условия<button type="button" onClick={() => patch({ conditions: [...editing.conditions, { field: "subject", operator: "contains", value: "" }] })} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[11px]">+ условие</button></div>
                <div className="space-y-1.5">
                  {editing.conditions.map((c, i) => (
                    <div key={i} className="grid grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)_minmax(0,1fr)_28px] gap-1.5">
                      <select className={field} value={c.field} onChange={e => setCondition(i, { field: e.target.value })}>{FIELDS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>
                      <select className={field} value={c.operator} onChange={e => setCondition(i, { operator: e.target.value })}>{OPERATORS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>
                      <input className={field} value={c.value} onChange={e => setCondition(i, { value: e.target.value })} placeholder="Значение" />
                      <button type="button" aria-label="Удалить условие" onClick={() => patch({ conditions: editing.conditions.filter((_, j) => j !== i) })} className="rounded border border-[var(--border)] text-red-400"><X size={13} className="m-auto" /></button>
                    </div>
                  ))}
                </div>
              </section>
              <section>
                <div className="mb-1 flex items-center gap-2 text-xs font-medium">Действия<button type="button" onClick={() => patch({ actions: [...editing.actions, { type: "label", value: "" }] })} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[11px]">+ действие</button></div>
                <div className="space-y-1.5">
                  {editing.actions.map((a, i) => (
                    <div key={i} className="grid grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)_28px] gap-1.5">
                      <select className={field} value={a.type} onChange={e => setAction(i, { type: e.target.value, value: e.target.value === "label" || e.target.value === "move" ? "" : a.value })}>{ACTIONS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>
                      {a.type === "label" ? (
                        <input className={field} list={`rule-labels-${i}`} value={a.value} onChange={e => setAction(i, { value: e.target.value })} placeholder="Метка (новая создастся автоматически)" />
                      ) : a.type === "move" ? (
                        <input className={field} list={`rule-folders-${i}`} value={a.value} onChange={e => setAction(i, { value: e.target.value })} placeholder="Папка назначения (не Trash/Архив)" />
                      ) : <span className="self-center text-[11px] text-[var(--muted)]">Без параметра</span>}
                      <button type="button" aria-label="Удалить действие" onClick={() => patch({ actions: editing.actions.filter((_, j) => j !== i) })} className="rounded border border-[var(--border)] text-red-400"><X size={13} className="m-auto" /></button>
                      {a.type === "label" && <datalist id={`rule-labels-${i}`}>{labels.map(l => <option key={l.id} value={l.name} />)}</datalist>}
                      {a.type === "move" && <datalist id={`rule-folders-${i}`}>{folders.map(f => <option key={f} value={f} />)}</datalist>}
                    </div>
                  ))}
                </div>
              </section>
              <div className="flex flex-wrap gap-2">
                <button type="button" disabled={busy || !editing.name.trim()} onClick={() => void save()} className="rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-white disabled:opacity-50">Сохранить правило</button>
                <button type="button" disabled={busy} onClick={() => void runPreview()} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 text-xs"><Eye size={13} />Предпросмотр совпадений</button>
                <button type="button" disabled={busy || !editing.id} onClick={() => void runApply()} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 text-xs"><Play size={13} />{selectedIds.length > 0 ? `Применить к выбранным (${selectedIds.length})` : "Применить к письмам"}</button>
                {editing.id !== undefined && <button type="button" onClick={() => void remove(editing.id)} className="ml-auto flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 text-xs text-red-400"><Trash2 size={13} />Удалить правило</button>}
              </div>
              {preview && <div className="rounded border border-[var(--border)] p-2 text-xs">
                <p className="mb-1 text-[var(--muted)]">Совпадений: {preview.total_matches}; ожидают загрузки текста письма: {preview.pending_body}.</p>
                {preview.matches.map((m, i) => <div key={i} className="truncate border-t border-[var(--border)] py-1">{m.sender} &lt;{m.address}&gt; · {m.subject || "Без темы"}</div>)}
                {preview.pending_body > 0 && <p className="mt-1 text-amber-400">Письма без загруженного текста будут обработаны в фоне после загрузки.</p>}
              </div>}
              {notice && <p role="status" className="text-xs text-emerald-400">{notice}</p>}
              {error && <p role="alert" className="text-xs text-red-400">{error}</p>}
            </div>
          ) : <p className="text-sm text-[var(--muted)]">Выберите правило или создайте новое. Автоматически применяются только к новым письмам; существующий архив не перебирается.</p>}
        </div>
      </div>
    </dialog>
  );
}
