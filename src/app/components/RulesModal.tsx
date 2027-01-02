"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Plus, X, Play, Eye, Trash2, ArrowUp, ArrowDown } from "lucide-react";
import type { Label, MailRule, RuleAction, RuleCondition } from "./workspaceTypes";
import { useDialogs } from "./Dialogs";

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

const field = "w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-xs text-[var(--text)]";

export function RulesPanel({ labels, folders, selectedIds = [], onChanged, onDirtyChange, onRegisterSave }: { labels: Label[]; folders: string[]; selectedIds?: number[]; onChanged?: () => void; onDirtyChange?: (dirty: boolean) => void; onRegisterSave?: (handler: (() => Promise<boolean>) | null) => void }) {
  const dialogs = useDialogs();
  const [rules, setRules] = useState<MailRule[]>([]);
  const [editing, setEditing] = useState<MailRule | null>(null);
  const [baseline, setBaseline] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [preview, setPreview] = useState<{ matches: { subject: string; sender: string; address: string }[]; total_matches: number; pending_body: number } | null>(null);

  async function load(resetBaseline = false) {
    try {
      const rows = await invoke<MailRule[]>("list_rules");
      setRules(rows);
      if ((resetBaseline || !baseline) && rows[0]) setBaseline(JSON.stringify(rows[0]));
      if (resetBaseline && !rows[0]) setBaseline("");
      setEditing(old => (resetBaseline ? null : old) ?? (rows[0] ? { ...rows[0], conditions: [...rows[0].conditions], actions: [...rows[0].actions] } : null));
    } catch (e) { setError(String(e)); }
  }
  useEffect(() => { setError(""); setNotice(""); setPreview(null); void load(); }, []);
  const dirty = !!editing && JSON.stringify(editing) !== baseline;
  const dirtyRef = useRef(onDirtyChange);
  dirtyRef.current = onDirtyChange;
  useEffect(() => { dirtyRef.current?.(dirty); }, [dirty]);
  useEffect(() => () => { dirtyRef.current?.(false); }, []);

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

  async function save(): Promise<MailRule | null> {
    if (!editing) return null;
    setBusy(true); setError(""); setNotice("");
    try {
      const saved = await invoke<MailRule>("save_rule", { rule: editing });
      setEditing(saved); setBaseline(JSON.stringify(saved)); setNotice("Правило сохранено");
      await load(); onChanged?.();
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
  async function selectRule(next: MailRule) {
    if (!await guardLeave("Переключить правило?", "Текущее правило изменено. Сохранить изменения перед переключением?")) return;
    const copy = { ...next, conditions: [...next.conditions], actions: [...next.actions] };
    setEditing(copy); setBaseline(JSON.stringify(next)); setPreview(null); setError(""); setNotice("");
  }
  async function createRule() {
    if (!await guardLeave("Создать новое правило?", "Текущее правило изменено. Сохранить изменения перед созданием нового?")) return;
    const next = blankRule(); setEditing(next); setBaseline(JSON.stringify(next)); setPreview(null); setNotice(""); setError("");
  }
  async function prepareRuleForAction(action: string): Promise<MailRule | null> {
    if (!editing) return null;
    if (!dirty) return editing;
    const choice = await dialogs.confirmUnsaved({
      title: "Правило изменено",
      message: `Сохранить изменения правила перед ${action}?`,
      saveLabel: "Сохранить",
      discardLabel: "Отменить изменения",
      cancelLabel: "Назад",
    });
    if (choice === "cancel") return null;
    if (choice === "discard") {
      const saved = editing.id !== undefined ? rules.find(r => r.id === editing.id) : undefined;
      if (saved) {
        const copy = { ...saved, conditions: [...saved.conditions], actions: [...saved.actions] };
        setEditing(copy); setBaseline(JSON.stringify(saved)); setPreview(null); setNotice("Изменения правила отменены");
      } else {
        setEditing(null); setBaseline(""); setPreview(null); setNotice("Изменения нового правила отменены");
      }
      return null;
    }
    return await save();
  }
  async function remove(id?: number) {
    if (id === undefined) return;
    if (dirty && !await guardLeave("Удалить правило?", "Несохранённые изменения правила будут потеряны.")) return;
    if (!await dialogs.confirm({ title: "Удалить правило?", message: "Письма не изменятся.", confirmLabel: "Удалить", danger: true })) return;
    try {
      await invoke("delete_rule", { id });
      setEditing(null); setBaseline(""); await load(true); onChanged?.();
    } catch (e) { setError(String(e)); }
  }
  async function shift(rule: MailRule, delta: number) {
    if (rule.id === undefined || (dirty && editing?.id === rule.id) || busy) return;
    try {
      await invoke("save_rule", { rule: { ...rule, priority: rule.priority + delta } });
      await load();
    } catch (e) { setError(String(e)); }
  }
  async function toggleRule(rule: MailRule) {
    if (rule.id === undefined || (dirty && editing?.id === rule.id) || busy) return;
    try {
      await invoke("save_rule", { rule: { ...rule, enabled: !rule.enabled, conditions: rule.conditions, actions: rule.actions } });
      await load();
    } catch (e) { setError(String(e)); }
  }
  async function runPreview() {
    const rule = await prepareRuleForAction("предпросмотром");
    if (!rule) return;
    setBusy(true); setError(""); setNotice(""); setPreview(null);
    try { setPreview(await invoke("preview_rule", { rule, limit: 30 })); }
    catch (e) { setError(String(e)); } finally { setBusy(false); }
  }
  async function runApply() {
    const rule = await prepareRuleForAction("применением");
    if (!rule?.id) return;
    const mailIds = selectedIds.length > 0 ? selectedIds : undefined;
    const scope = mailIds ? `к выбранным письмам (${mailIds.length})` : "к последним письмам";
    if (!await dialogs.confirm({ title: "Применить правило?", message: `Применить выбранное правило ${scope}? Удаление и архивирование не выполняются.`, confirmLabel: "Применить" })) return;
    setBusy(true); setError(""); setNotice("");
    try {
      const result = await invoke<{ applied: number; pending_body: number }>("apply_rules", { ruleIds: [rule.id], mailIds });
      setNotice(`Совпадений обработано: ${result.applied}. Ожидают загрузки текста: ${result.pending_body}.`);
      onChanged?.();
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  }

  return (
    <div>
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <h3 className="text-lg font-semibold">Правила автоматической сортировки</h3>
        <span className="text-[11px] text-[var(--muted)]">Локальный движок · удаление и архивирование запрещены · архив не обрабатывается массово</span>
        {dirty && <span className="rounded-full bg-[var(--warning-bg)] px-2 py-0.5 text-[11px] text-[var(--warning)]">Не сохранено</span>}
      </div>
      <div className="grid min-h-[420px] grid-cols-1 gap-3 md:grid-cols-[240px_minmax(0,1fr)]">
        <div className="flex min-h-0 flex-col rounded-[var(--radius-md)] border border-[var(--border)] p-3">
          <button type="button" onClick={() => void createRule()} className="mb-2 flex items-center justify-center gap-1 rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)]"><Plus size={13} />Новое правило</button>
          <div className="min-h-0 flex-1 space-y-1 overflow-y-auto">
            {sorted.map(r => (
              <div key={r.id} className={`flex items-center gap-1 rounded px-1 ${editing?.id === r.id ? "bg-[var(--selected)]" : "hover:bg-[var(--hover)]"}`}>
                <button type="button" onClick={() => void selectRule(r)} className="min-w-0 flex-1 py-1.5 text-left text-xs">
                  <span className="block truncate">{r.enabled ? "" : "○ "}{r.name}</span>
                  <span className="block text-[10px] text-[var(--muted)]">Приоритет {r.priority}{r.stop ? " · стоп" : ""}</span>
                </button>
                <button type="button" disabled={dirty && editing?.id === r.id} title="Выше приоритетом" aria-label="Выше приоритетом" onClick={() => void shift(r, -10)} className="p-1 text-[var(--muted)] disabled:opacity-40"><ArrowUp size={12} /></button>
                <button type="button" disabled={dirty && editing?.id === r.id} title="Ниже приоритетом" aria-label="Ниже приоритетом" onClick={() => void shift(r, 10)} className="p-1 text-[var(--muted)] disabled:opacity-40"><ArrowDown size={12} /></button>
                <button type="button" disabled={r.id === undefined || (dirty && editing?.id === r.id)} title={r.enabled ? "Отключить" : "Включить"} onClick={() => void toggleRule(r)} className="p-1 text-[10px] text-[var(--muted)] disabled:opacity-40">{r.enabled ? "Вкл" : "Выкл"}</button>
              </div>
            ))}
            {sorted.length === 0 && <p className="p-2 text-xs text-[var(--muted)]">Правил пока нет</p>}
          </div>
        </div>
        <div className="min-h-0 overflow-y-auto rounded-[var(--radius-md)] border border-[var(--border)] p-4">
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
                      <button type="button" aria-label="Удалить условие" onClick={() => patch({ conditions: editing.conditions.filter((_, j) => j !== i) })} className="rounded border border-[var(--border)] text-[var(--error)]"><X size={13} className="m-auto" /></button>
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
                      <button type="button" aria-label="Удалить действие" onClick={() => patch({ actions: editing.actions.filter((_, j) => j !== i) })} className="rounded border border-[var(--border)] text-[var(--error)]"><X size={13} className="m-auto" /></button>
                      {a.type === "label" && <datalist id={`rule-labels-${i}`}>{labels.map(l => <option key={l.id} value={l.name} />)}</datalist>}
                      {a.type === "move" && <datalist id={`rule-folders-${i}`}>{folders.map(f => <option key={f} value={f} />)}</datalist>}
                    </div>
                  ))}
                </div>
              </section>
              <div className="flex flex-wrap gap-2">
                <button type="button" disabled={busy || !editing.name.trim()} onClick={() => void save()} className="rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)] disabled:opacity-50">Сохранить правило</button>
                <button type="button" disabled={busy} onClick={() => void runPreview()} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 text-xs"><Eye size={13} />Предпросмотр совпадений</button>
                <button type="button" disabled={busy || !editing.id} onClick={() => void runApply()} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 text-xs"><Play size={13} />{selectedIds.length > 0 ? `Применить к выбранным (${selectedIds.length})` : "Применить к письмам"}</button>
                {editing.id !== undefined && <button type="button" onClick={() => void remove(editing.id)} className="ml-auto flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1.5 text-xs text-[var(--error)]"><Trash2 size={13} />Удалить правило</button>}
              </div>
              {preview && <div className="rounded border border-[var(--border)] p-2 text-xs">
                <p className="mb-1 text-[var(--muted)]">Совпадений: {preview.total_matches}; ожидают загрузки текста письма: {preview.pending_body}.</p>
                {preview.matches.map((m, i) => <div key={i} className="truncate border-t border-[var(--border)] py-1">{m.sender} &lt;{m.address}&gt; · {m.subject || "Без темы"}</div>)}
                {preview.pending_body > 0 && <p className="mt-1 text-[var(--warning)]">Письма без загруженного текста будут обработаны в фоне после загрузки.</p>}
              </div>}
              {notice && <p role="status" className="text-xs text-[var(--success)]">{notice}</p>}
              {error && <p role="alert" className="text-xs text-[var(--error)]">{error}</p>}
            </div>
          ) : <p className="text-sm text-[var(--muted)]">Выберите правило или создайте новое. Автоматически применяются только к новым письмам; существующий архив не перебирается.</p>}
        </div>
      </div>
    </div>
  );
}

export default function RulesModal({ open, onClose, labels, folders, selectedIds = [], onChanged }: { open: boolean; onClose: () => void; labels: Label[]; folders: string[]; selectedIds?: number[]; onChanged?: () => void }) {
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
  if (!open) return null;
  const requestClose = async () => {
    if (dirty) {
      const choice = await dialogs.confirmUnsaved({ title: "Закрыть правила?", message: "Есть несохранённые изменения правила.", saveLabel: "Сохранить", discardLabel: "Не сохранять", cancelLabel: "Отмена" });
      if (choice === "cancel") return;
      if (choice === "save" && saveRef.current && !await saveRef.current()) return;
    }
    onClose();
  };
  return (
    <dialog ref={ref} aria-label="Правила автоматической сортировки" onCancel={e => { e.preventDefault(); void requestClose(); }} className="m-auto flex h-[min(740px,calc(100dvh-32px))] w-[min(980px,calc(100vw-32px))] flex-col overflow-hidden rounded-2xl border border-[var(--border)] bg-[var(--input)] p-0 text-[var(--text)] shadow-2xl backdrop:bg-black/60">
      <header className="flex shrink-0 items-center gap-3 border-b border-[var(--border)] px-4 py-3">
        <span className="font-semibold">Правила автоматической сортировки</span>
        <button type="button" className="ml-auto rounded p-1 hover:bg-[var(--hover)]" onClick={() => void requestClose()} aria-label="Закрыть"><X size={18} /></button>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto p-4"><RulesPanel labels={labels} folders={folders} selectedIds={selectedIds} onChanged={onChanged} onDirtyChange={setDirty} onRegisterSave={handler => { saveRef.current = handler; }} /></div>
    </dialog>
  );
}
