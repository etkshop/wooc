"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { Search, Star, FileText, Zap } from "lucide-react";
import type { MailTemplate } from "./workspaceTypes";
import { applyTemplateVariables } from "./sanitize";

interface Props {
  templates: MailTemplate[];
  onInsert: (template: MailTemplate, bodyHtml: string, bodyText: string, subject: string) => void;
  vars: Record<string, string | undefined>;
  disabled?: boolean;
  compact?: boolean;
  iconOnly?: boolean;
  onManage?: () => void;
}

export function renderTemplate(template: MailTemplate, vars: Record<string, string | undefined>) {
  const text = applyTemplateVariables(template.bodyText || "", vars);
  const html = template.bodyHtml ? applyTemplateVariables(template.bodyHtml, vars) : "";
  const subject = applyTemplateVariables(template.subject || "", vars);
  return { html, text, subject };
}

export default function TemplatePicker({ templates, onInsert, vars, disabled, compact, iconOnly, onManage }: Props) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setOpen(false); } };
    const onDown = (event: MouseEvent) => { if (!rootRef.current?.contains(event.target as globalThis.Node)) setOpen(false); };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("mousedown", onDown);
    return () => { window.removeEventListener("keydown", onKey, true); window.removeEventListener("mousedown", onDown); };
  }, [open]);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("");
  const categories = useMemo(() => Array.from(new Set(templates.map(t => t.category).filter(Boolean))), [templates]);
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return templates.filter(t => {
      if (category === "__quick" ? t.category !== "Быстрый ответ" : category && t.category !== category) return false;
      if (!q) return true;
      return [t.name, t.category, t.subject, t.bodyText].some(v => v.toLowerCase().includes(q));
    });
  }, [templates, query, category]);

  function insert(t: MailTemplate) {
    if (disabled) return;
    const rendered = renderTemplate(t, vars);
    onInsert(t, rendered.html, rendered.text, rendered.subject);
    setOpen(false);
  }
  return (
    <div ref={rootRef} className="relative inline-block">
      <button type="button" disabled={disabled} onClick={() => setOpen(v => !v)} aria-label="Вставить шаблон или быстрый ответ" aria-expanded={open} className={`flex items-center justify-center rounded text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:opacity-40 ${iconOnly ? "h-8 w-8" : `gap-1 border border-[var(--border)] px-2 py-1 ${compact ? "h-7" : ""}`}`} title="Вставить шаблон или быстрый ответ">
        {compact ? <Zap size={iconOnly ? 17 : 13} /> : <FileText size={13} />}
        {!iconOnly && "Шаблоны"}
      </button>
      {open && (
        <div className="absolute left-0 top-full z-50 mt-1 w-[360px] max-w-[80vw] rounded-lg border border-[var(--border)] bg-[var(--surface)] p-2 shadow-2xl">
          <div className="flex items-center gap-1 rounded border border-[var(--border)] bg-[var(--input)] px-2">
            <Search size={13} className="text-[var(--muted)]" />
            <input autoFocus value={query} onChange={e => setQuery(e.target.value)} placeholder="Найти шаблон…" className="h-7 min-w-0 flex-1 bg-transparent text-xs" />
          </div>
          <div className="mt-1.5 flex flex-wrap gap-1">
            <button type="button" onClick={() => setCategory("")} className={`rounded px-1.5 py-0.5 text-[11px] ${category === "" ? "bg-[var(--selected)]" : "text-[var(--muted)] hover:bg-[var(--hover)]"}`}>Все</button>
            <button type="button" onClick={() => setCategory("__quick")} className={`rounded px-1.5 py-0.5 text-[11px] ${category === "__quick" ? "bg-[var(--selected)]" : "text-[var(--muted)] hover:bg-[var(--hover)]"}`}>Быстрые ответы</button>
            {categories.filter(c => c !== "Быстрый ответ").map(c => <button type="button" key={c} onClick={() => setCategory(c)} className={`rounded px-1.5 py-0.5 text-[11px] ${category === c ? "bg-[var(--selected)]" : "text-[var(--muted)] hover:bg-[var(--hover)]"}`}>{c}</button>)}
          </div>
          <div className="mt-1.5 max-h-64 overflow-y-auto">
            {filtered.length === 0 && <p className="p-3 text-center text-xs text-[var(--muted)]">Шаблонов не найдено</p>}
            {filtered.map(t => (
              <button type="button" key={t.id} onClick={() => insert(t)} className="flex w-full items-start gap-2 rounded px-2 py-1.5 text-left text-xs hover:bg-[var(--hover)]">
                {t.favorite && <Star size={12} fill="currentColor" className="mt-0.5 shrink-0 text-[var(--warning)]" />}
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-[var(--text)]">{t.name}</span>
                  <span className="block truncate text-[10px] text-[var(--muted)]">{[t.category, t.subject].filter(Boolean).join(" · ") || t.bodyText.slice(0, 60)}</span>
                </span>
              </button>
            ))}
          </div>
          {onManage && <button type="button" onClick={() => { setOpen(false); onManage(); }} className="mt-1 w-full border-t border-[var(--border)] pt-1.5 text-left text-[11px] text-[var(--accent)]">Управление шаблонами…</button>}
        </div>
      )}
    </div>
  );
}
