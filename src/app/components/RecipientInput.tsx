"use client";

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { X } from "lucide-react";
import { validEmail } from "./sanitize";

export interface RecipientSuggestion {
  email: string;
  name?: string | null;
  organization?: string | null;
  frequency: number;
  last_used: number;
}

interface RecipientInputProps {
  id?: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  className?: string;
  disabled?: boolean;
  exclude?: string[];
}

function parse(value: string): string[] {
  return value.split(/[;,]/).map(v => v.trim()).filter(Boolean);
}

export default function RecipientInput({ id, value, onChange, placeholder = "mail@example.com", className = "", disabled = false, exclude = [] }: RecipientInputProps) {
  const [tokens, setTokens] = useState<string[]>(() => parse(value));
  const [text, setText] = useState("");
  const [suggestions, setSuggestions] = useState<RecipientSuggestion[]>([]);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [error, setError] = useState("");
  const emitted = useRef(value);
  const excluded = new Set(exclude.map(e => e.trim().toLowerCase()));

  useEffect(() => {
    if (value !== emitted.current) {
      emitted.current = value;
      setTokens(parse(value));
      setText("");
    }
  }, [value]);

  useEffect(() => {
    if (disabled) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void invoke<RecipientSuggestion[]>("recipient_suggestions_cmd", { query: text.trim(), limit: 8 })
        .then(rows => {
          if (cancelled) return;
          const present = new Set([...tokens, text.trim()].filter(Boolean).map(v => v.toLowerCase()));
          setSuggestions(rows.filter(r => !present.has(r.email.toLowerCase()) && !excluded.has(r.email.toLowerCase())));
          setActive(0);
        })
        .catch(() => { if (!cancelled) setSuggestions([]); });
    }, 100);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [text, tokens, disabled, open]);

  function emit(nextTokens: string[], nextText = text) {
    const all = [...nextTokens];
    if (nextText.trim()) all.push(nextText.trim());
    const out = all.join(", ");
    emitted.current = out;
    onChange(out);
  }

  function addToken(raw: string) {
    const parts = raw.split(/[;,]/).map(v => v.trim()).filter(Boolean);
    if (!parts.length) return;
    const next = [...tokens];
    let invalid = "";
    for (const part of parts) {
      if (!validEmail(part)) { invalid = part; continue; }
      if (next.some(t => t.toLowerCase() === part.toLowerCase()) || excluded.has(part.toLowerCase())) continue;
      next.push(part);
    }
    setError(invalid ? `Проверьте адрес: ${invalid}` : "");
    setTokens(next);
    setText("");
    setSuggestions([]);
    setOpen(false);
    emit(next, "");
  }

  function commitText() {
    if (!text.trim()) return;
    addToken(text);
  }

  function removeToken(index: number) {
    const next = tokens.filter((_, i) => i !== index);
    setTokens(next);
    emit(next, text);
  }

  function choose(s: RecipientSuggestion) {
    const next = tokens.some(t => t.toLowerCase() === s.email.toLowerCase()) ? tokens : [...tokens, s.email];
    setTokens(next);
    setText("");
    setOpen(false);
    setError("");
    emit(next, "");
  }

  const inputClass = className || "min-w-0 flex-1 bg-transparent py-2 text-sm text-[var(--text)] placeholder:text-[var(--muted)]";
  return (
    <div className="relative min-w-0 flex-1">
      <div className={`flex min-h-9 flex-wrap items-center gap-1 ${className ? "" : "py-1"}`} onClick={() => document.getElementById(id ?? "")?.focus()}>
        {tokens.map((token, index) => (
          <span key={token.toLowerCase() + index} className="inline-flex max-w-full items-center gap-1 rounded bg-[var(--selected)] px-1.5 py-0.5 text-xs text-[var(--text)]">
            <span className="max-w-52 truncate" title={token}>{token}</span>
            {!disabled && <button type="button" aria-label={`Убрать ${token}`} onClick={e => { e.stopPropagation(); removeToken(index); }} className="text-[var(--muted)] hover:text-[var(--text)]"><X size={11} /></button>}
          </span>
        ))}
        <input
          id={id}
          value={text}
          disabled={disabled}
          autoComplete="off"
          spellCheck={false}
          placeholder={tokens.length ? "" : placeholder}
          onChange={e => { setText(e.target.value); setOpen(true); setError(""); emit(tokens, e.target.value); }}
          onFocus={() => setOpen(true)}
          onBlur={() => window.setTimeout(() => { setOpen(false); if (text.trim() && validEmail(text.trim())) commitText(); }, 120)}
          onKeyDown={e => {
            if (open && suggestions.length) {
              if (e.key === "ArrowDown") { e.preventDefault(); setActive(v => (v + 1) % suggestions.length); return; }
              if (e.key === "ArrowUp") { e.preventDefault(); setActive(v => (v - 1 + suggestions.length) % suggestions.length); return; }
              if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); choose(suggestions[active]); return; }
              if (e.key === "Escape") { e.preventDefault(); setOpen(false); return; }
            }
            if (e.key === "Enter" || e.key === "," || e.key === ";") { e.preventDefault(); commitText(); return; }
            if (e.key === "Backspace" && !text && tokens.length) { removeToken(tokens.length - 1); }
          }}
          onPaste={e => {
            const pasted = e.clipboardData.getData("text");
            if (/[,;]/.test(pasted) || pasted.includes(" ")) {
              e.preventDefault();
              addToken(pasted);
            }
          }}
          className={`${inputClass} min-w-28 flex-1`}
        />
      </div>
      {error && <p role="alert" className="pb-1 text-[11px] text-[var(--error)]">{error}</p>}
      {open && suggestions.length > 0 && (
        <div role="listbox" className="absolute left-0 right-0 top-full z-40 max-h-64 overflow-y-auto rounded-lg border border-[var(--border)] bg-[var(--surface)] p-1 shadow-xl">
          {suggestions.map((s, i) => (
            <button
              type="button"
              role="option"
              aria-selected={i === active}
              key={s.email}
              onMouseDown={e => { e.preventDefault(); choose(s); }}
              onMouseEnter={() => setActive(i)}
              className={`flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-xs ${i === active ? "bg-[var(--selected)]" : "hover:bg-[var(--hover)]"}`}
            >
              <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-[var(--accent)] text-[10px] font-semibold text-white">{(s.name || s.email).slice(0, 2).toUpperCase()}</span>
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[var(--text)]">{s.name || s.email}</span>
                <span className="block truncate text-[10px] text-[var(--muted)]">{s.email}{s.organization ? ` · ${s.organization}` : ""}</span>
              </span>
              <span className="shrink-0 text-[10px] tabular-nums text-[var(--muted)]">{s.frequency > 1 ? `${s.frequency}×` : ""}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
