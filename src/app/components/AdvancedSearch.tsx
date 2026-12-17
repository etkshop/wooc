"use client";

import { useEffect, useState } from "react";
import { SlidersHorizontal, X } from "lucide-react";
import type { Label, SearchFilters } from "./workspaceTypes";
import { activeFilterCount } from "./workspaceTypes";

interface Props {
  filters: SearchFilters;
  onChange: (next: SearchFilters) => void;
  labels: Label[];
  accounts: { login: string; key: string }[];
  folders: string[];
}

const field = "h-8 w-full rounded border border-[var(--border)] bg-[var(--surface)] px-2 text-xs text-[var(--text)] placeholder:text-[var(--muted)]";
const labelClass = "flex min-w-0 flex-col gap-1 text-[10px] uppercase tracking-wide text-[var(--muted)]";

export default function AdvancedSearch({ filters, onChange, labels, accounts, folders }: Props) {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setOpen(false); } };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open]);
  const count = activeFilterCount(filters);
  const patch = (next: Partial<SearchFilters>) => onChange({ ...filters, ...next });
  const dateToEpoch = (value: string, endOfDay: boolean) => {
    if (!value) return null;
    const date = new Date(value + (endOfDay ? "T23:59:59" : "T00:00:00"));
    const time = date.getTime();
    return Number.isNaN(time) ? null : Math.floor(time / 1000);
  };
  const dateValue = (epoch?: number | null) => {
    if (!epoch) return "";
    const d = new Date(epoch * 1000);
    if (Number.isNaN(d.getTime())) return "";
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  };
  const reset = () =>
    onChange({
      query: "",
      subject: "",
      sender: "",
      recipient: "",
      body: "",
      attachmentName: "",
      attachmentType: "",
      hasAttachment: null,
      dateFrom: null,
      dateTo: null,
      account: null,
      folder: "",
      labels: [],
      unread: null,
      starred: null,
    });
  const toggleLabel = (id: number) => {
    const current = filters.labels ?? [];
    patch({ labels: current.includes(id) ? current.filter(v => v !== id) : [...current, id] });
  };
  const tri = (value: boolean | null | undefined) =>
    value === true ? "yes" : value === false ? "no" : "any";
  const setTri = (raw: string) => (raw === "yes" ? true : raw === "no" ? false : null);

  return (
    <div className="relative shrink-0">
      <button
        type="button"
        title="Расширенные фильтры"
        aria-label="Расширенные фильтры"
        aria-expanded={open}
        onClick={() => setOpen(v => !v)}
        className={`relative flex h-7 items-center gap-1 rounded border px-1.5 text-xs ${count ? "border-[var(--accent)] text-[var(--accent)]" : "border-transparent text-[var(--muted)] hover:bg-[var(--hover)]"}`}
      >
        <SlidersHorizontal size={14} />
        {count > 0 && <span className="tabular-nums">{count}</span>}
      </button>
      {open && (
        <div className="absolute right-0 top-full z-50 mt-2 w-[420px] max-w-[calc(100vw-32px)] rounded-lg border border-[var(--border)] bg-[var(--input)] p-3 shadow-2xl">
          <div className="mb-2 flex items-center gap-2">
            <span className="text-xs font-medium">Расширенный поиск</span>
            <span className="truncate text-[10px] text-[var(--muted)]">Локальный индекс, без сети</span>
            <button type="button" className="ml-auto rounded p-1 hover:bg-[var(--hover)]" aria-label="Закрыть фильтры" onClick={() => setOpen(false)}><X size={14} /></button>
          </div>
          <div className="grid grid-cols-2 gap-2">
            <label className={`${labelClass} col-span-2`}>Текст письма и вложений
              <input className={field} value={filters.query ?? ""} onChange={e => patch({ query: e.target.value })} placeholder="Слово или фраза" />
            </label>
            <label className={labelClass}>Тема
              <input className={field} value={filters.subject ?? ""} onChange={e => patch({ subject: e.target.value })} />
            </label>
            <label className={labelClass}>Отправитель
              <input className={field} value={filters.sender ?? ""} onChange={e => patch({ sender: e.target.value })} placeholder="Имя или email" />
            </label>
            <label className={labelClass}>Получатель (To/Cc)
              <input className={field} value={filters.recipient ?? ""} onChange={e => patch({ recipient: e.target.value })} />
            </label>
            <label className={labelClass}>Текст письма
              <input className={field} value={filters.body ?? ""} onChange={e => patch({ body: e.target.value })} placeholder="Только загруженные письма" />
            </label>
            <label className={labelClass}>Название вложения
              <input className={field} value={filters.attachmentName ?? ""} onChange={e => patch({ attachmentName: e.target.value })} />
            </label>
            <label className={labelClass}>Тип вложения
              <input className={field} value={filters.attachmentType ?? ""} onChange={e => patch({ attachmentType: e.target.value })} placeholder="pdf, image/png…" />
            </label>
            <label className={labelClass}>Вложения
              <select className={field} value={tri(filters.hasAttachment)} onChange={e => patch({ hasAttachment: setTri(e.target.value) })}>
                <option value="any">Не важно</option><option value="yes">Есть</option><option value="no">Нет</option>
              </select>
            </label>
            <label className={labelClass}>Прочитано
              <select className={field} value={filters.unread === null || filters.unread === undefined ? "any" : filters.unread ? "unread" : "read"} onChange={e => patch({ unread: e.target.value === "any" ? null : e.target.value === "unread" })}>
                <option value="any">Не важно</option><option value="unread">Непрочитанные</option><option value="read">Прочитанные</option>
              </select>
            </label>
            <label className={labelClass}>Важность
              <select className={field} value={tri(filters.starred)} onChange={e => patch({ starred: setTri(e.target.value) })}>
                <option value="any">Не важно</option><option value="yes">Важные</option><option value="no">Обычные</option>
              </select>
            </label>
            <label className={labelClass}>Аккаунт
              <select className={field} value={filters.account ?? ""} onChange={e => patch({ account: e.target.value || null })}>
                <option value="">Все аккаунты</option>
                {accounts.map(a => <option key={a.key} value={a.key}>{a.login}</option>)}
              </select>
            </label>
            <label className={labelClass}>Папка
              <input className={field} list="advanced-search-folders" value={filters.folder ?? ""} onChange={e => patch({ folder: e.target.value })} placeholder="Любая папка" />
              <datalist id="advanced-search-folders">{folders.map(f => <option key={f} value={f} />)}</datalist>
            </label>
            <label className={labelClass}>Дата с
              <input type="date" className={field} value={dateValue(filters.dateFrom)} onChange={e => patch({ dateFrom: dateToEpoch(e.target.value, false) })} />
            </label>
            <label className={labelClass}>Дата по
              <input type="date" className={field} value={dateValue(filters.dateTo)} onChange={e => patch({ dateTo: dateToEpoch(e.target.value, true) })} />
            </label>
          </div>
          {labels.length > 0 && (
            <div className="mt-2">
              <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">Метки (все выбранные)</div>
              <div className="flex flex-wrap gap-1">
                {labels.map(l => {
                  const active = (filters.labels ?? []).includes(l.id);
                  return (
                    <button key={l.id} type="button" aria-pressed={active} onClick={() => toggleLabel(l.id)} className={`flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] ${active ? "border-[var(--accent)] bg-[var(--selected)]" : "border-[var(--border)] text-[var(--muted)] hover:bg-[var(--hover)]"}`}>
                      <span className="h-2 w-2 rounded-full" style={{ background: l.color }} />{l.name}
                    </button>
                  );
                })}
              </div>
            </div>
          )}
          <div className="mt-3 flex items-center gap-2 border-t border-[var(--border)] pt-2">
            <button type="button" onClick={reset} disabled={count === 0 && !filters.query} className="rounded border border-[var(--border)] px-2 py-1 text-xs disabled:opacity-40">Сбросить фильтры</button>
            <span className="text-[10px] text-[var(--muted)]">Активных: {count}</span>
            <button type="button" onClick={() => setOpen(false)} className="ml-auto rounded bg-[var(--accent)] px-3 py-1 text-xs text-[var(--on-accent)]">Готово</button>
          </div>
        </div>
      )}
    </div>
  );
}
