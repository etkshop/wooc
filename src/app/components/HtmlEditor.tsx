"use client";

import { useEffect, useRef, useState } from "react";
import {
  Bold, Italic, Underline, Strikethrough, AlignLeft, AlignCenter, AlignRight,
  List, ListOrdered, Link as LinkIcon, Quote, Image as ImageIcon, Eraser, Undo2, Redo2, Code2, Eye, Check, X,
} from "lucide-react";
import { htmlToText, sanitizeHtml, textToHtml } from "./sanitize";
import { useDialogs } from "./Dialogs";

interface HtmlEditorProps {
  html: string;
  onChange: (html: string, text: string) => void;
  placeholder?: string;
  minHeightClass?: string;
  ariaLabel?: string;
  disabled?: boolean;
  compact?: boolean;
  toolbarOpen?: boolean;
}

const tool = "flex h-7 min-w-7 items-center justify-center gap-1 rounded px-1.5 text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:opacity-40";
const toolActive = "bg-[var(--selected)] text-[var(--text)]";

export default function HtmlEditor({
  html,
  onChange,
  placeholder = "Напишите сообщение…",
  minHeightClass = "min-h-48",
  ariaLabel = "Текст письма",
  disabled = false,
  compact = false,
  toolbarOpen,
}: HtmlEditorProps) {
  const dialogs = useDialogs();
  const [mode, setMode] = useState<"rich" | "plain">("rich");
  const [plain, setPlain] = useState("");
  const [active, setActive] = useState<Record<string, boolean>>({});
  const [linkOpen, setLinkOpen] = useState(false);
  const [linkUrl, setLinkUrl] = useState("");
  const [linkError, setLinkError] = useState("");
  const editorRef = useRef<HTMLDivElement>(null);
  const linkInputRef = useRef<HTMLInputElement>(null);
  const lastEmitted = useRef<string | null>(null);
  const plainValueRef = useRef<string>("");
  const fileRef = useRef<HTMLInputElement>(null);
  const plainRef = useRef<HTMLTextAreaElement>(null);
  const savedRange = useRef<Range | null>(null);
  const lastSelection = useRef<Range | null>(null);

  const currentText = () => {
    if (mode === "plain") return plainValueRef.current;
    return htmlToText(editorRef.current?.innerHTML ?? html);
  };
  const emitRich = () => {
    const raw = editorRef.current?.innerHTML ?? "";
    lastEmitted.current = raw;
    onChange(raw, htmlToText(raw));
  };
  const emitPlain = (value: string) => {
    plainValueRef.current = value;
    lastEmitted.current = textToHtml(value);
    onChange(textToHtml(value), value);
  };

  useEffect(() => {
    if (mode !== "rich") return;
    const el = editorRef.current;
    if (!el) return;
    if (lastEmitted.current === html) return;
    if (el.innerHTML !== html) el.innerHTML = html;
  }, [html, mode]);

  useEffect(() => {
    if (mode !== "plain") return;
    if (lastEmitted.current === html) return;
    const next = html ? htmlToText(html) : "";
    plainValueRef.current = next;
    setPlain(next);
  }, [mode, html]);

  useEffect(() => {
    if (!compact || mode !== "plain") return;
    const el = plainRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(Math.max(el.scrollHeight, 72), 160)}px`;
  }, [compact, mode, plain]);

  useEffect(() => {
    if (!compact || mode !== "rich") return;
    const el = editorRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(Math.max(el.scrollHeight, 72), 160)}px`;
  }, [compact, mode, html]);

  const showToolbar = compact ? toolbarOpen ?? false : true;

  const captureSelection = () => {
    const el = editorRef.current;
    const selection = window.getSelection();
    if (!el || !selection || !selection.rangeCount) return;
    const range = selection.getRangeAt(0);
    if (!el.contains(range.commonAncestorContainer)) return;
    lastSelection.current = range.cloneRange();
  };

  useEffect(() => {
    if (mode !== "rich") return;
    const update = () => {
      captureSelection();
      if (disabled) return;
      const el = editorRef.current;
      const selection = window.getSelection();
      if (!el || !selection?.rangeCount) return;
      if (!el.contains(selection.getRangeAt(0).commonAncestorContainer)) return;
      const state: Record<string, boolean> = {};
      for (const command of ["bold", "italic", "underline", "strikeThrough", "justifyLeft", "justifyCenter", "justifyRight", "insertUnorderedList", "insertOrderedList"]) {
        try { state[command] = document.queryCommandState(command); } catch { state[command] = false; }
      }
      setActive(state);
    };
    document.addEventListener("selectionchange", update);
    return () => document.removeEventListener("selectionchange", update);
  }, [mode, disabled]);

  function restoreSelection() {
    const el = editorRef.current;
    if (!el) return;
    el.focus();
    const range = savedRange.current ?? lastSelection.current;
    if (!range) return;
    const selection = window.getSelection();
    if (!selection) return;
    selection.removeAllRanges();
    selection.addRange(range);
  }

  function exec(command: string, value?: string) {
    if (disabled) return;
    restoreSelection();
    document.execCommand(command, false, value);
    emitRich();
    captureSelection();
    const selection = window.getSelection();
    if (selection?.rangeCount) lastSelection.current = selection.getRangeAt(0).cloneRange();
  }

  function openLinkDialog() {
    if (disabled) return;
    captureSelection();
    if (lastSelection.current) savedRange.current = lastSelection.current.cloneRange();
    setLinkUrl("");
    setLinkError("");
    setLinkOpen(true);
    window.requestAnimationFrame(() => linkInputRef.current?.focus());
  }

  function applyLink() {
    const url = linkUrl.trim();
    if (!url) { setLinkOpen(false); return; }
    if (!/^(https?:|mailto:|tel:)/i.test(url)) {
      setLinkError("Допустимы только http(s), mailto и tel ссылки.");
      linkInputRef.current?.focus();
      return;
    }
    setLinkOpen(false);
    setLinkError("");
    if (mode === "plain") {
      emitPlain(`${plainValueRef.current}${plainValueRef.current ? "\n" : ""}${url}`);
      return;
    }
    exec("createLink", url);
  }

  function insertImageFile(files: FileList | null) {
    const file = files?.[0];
    if (!file) return;
    if (!file.type.startsWith("image/") || file.size > 2 * 1024 * 1024) {
      void dialogs.alert({ title: "Недопустимое изображение", message: "Выберите изображение до 2 МБ.", tone: "warning" });
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const url = String(reader.result ?? "");
      if (mode === "plain") {
        emitPlain(`${plainValueRef.current}\n[изображение] ${file.name}`);
      } else {
        exec("insertImage", url);
      }
    };
    reader.readAsDataURL(file);
  }

  function onPaste(e: React.ClipboardEvent<HTMLDivElement>) {
    e.preventDefault();
    const htmlData = e.clipboardData.getData("text/html");
    const textData = e.clipboardData.getData("text/plain");
    if (htmlData) {
      document.execCommand("insertHTML", false, sanitizeHtml(htmlData));
    } else if (textData) {
      document.execCommand("insertText", false, textData);
    }
    emitRich();
  }

  const switchMode = () => {
    if (disabled) return;
    if (mode === "rich") {
      const text = htmlToText(editorRef.current?.innerHTML ?? html);
      lastEmitted.current = textToHtml(text);
      plainValueRef.current = text;
      setPlain(text);
      setMode("plain");
      setLinkOpen(false);
      onChange(textToHtml(text), text);
    } else {
      const text = plainValueRef.current;
      const nextHtml = textToHtml(text);
      lastEmitted.current = null;
      setMode("rich");
      onChange(nextHtml, text);
    }
  };

  const btn = (command: string, title: string, icon: React.ReactNode, value?: string) => (
    <button type="button" disabled={disabled} aria-pressed={!!active[command]} className={`${tool} ${active[command] ? toolActive : ""}`} title={title} aria-label={title} onMouseDown={e => { e.preventDefault(); captureSelection(); savedRange.current = lastSelection.current?.cloneRange() ?? null; }} onClick={() => exec(command, value)}>{icon}</button>
  );

  return (
    <div className="overflow-hidden rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--input)] focus-within:border-[var(--border-strong)]">
      {showToolbar && <div className="flex flex-wrap items-center gap-0.5 border-b border-[var(--border)] bg-[var(--surface)] px-1.5 py-1">
        {mode === "rich" ? (
          <>
            <div className="flex items-center gap-0.5" role="group" aria-label="Начертание">
              {btn("bold", "Жирный (Ctrl+B)", <Bold size={14} />)}
              {btn("italic", "Курсив (Ctrl+I)", <Italic size={14} />)}
              {btn("underline", "Подчёркнутый (Ctrl+U)", <Underline size={14} />)}
              {btn("strikeThrough", "Зачёркнутый", <Strikethrough size={14} />)}
            </div>
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <div className="flex items-center gap-0.5" role="group" aria-label="Размер и цвет">
              <select aria-label="Размер текста" title="Размер текста" disabled={disabled} className="h-7 rounded bg-transparent px-1 text-xs text-[var(--muted)] hover:bg-[var(--hover)]" onMouseDown={captureSelection} onChange={e => { const v = e.target.value; e.target.value = ""; if (v) exec("fontSize", v); }}>
                <option value="">Размер</option>
                <option value="2">Мелкий</option>
                <option value="3">Обычный</option>
                <option value="4">Крупный</option>
                <option value="5">Большой</option>
                <option value="6">Очень большой</option>
              </select>
              <label className="relative flex h-7 w-7 cursor-pointer items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--hover)]" title="Цвет текста">
                <span className="text-xs font-semibold">A</span>
                <span className="absolute bottom-1 left-1 right-1 h-0.5 rounded bg-current opacity-70" />
                <input type="color" aria-label="Цвет текста" title="Цвет текста" disabled={disabled} defaultValue="#e8e9ef" className="absolute inset-0 h-full w-full cursor-pointer opacity-0" onMouseDown={captureSelection} onChange={e => exec("foreColor", e.target.value)} />
              </label>
            </div>
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <div className="flex items-center gap-0.5" role="group" aria-label="Абзац">
              {btn("justifyLeft", "По левому краю", <AlignLeft size={14} />)}
              {btn("justifyCenter", "По центру", <AlignCenter size={14} />)}
              {btn("justifyRight", "По правому краю", <AlignRight size={14} />)}
              {btn("insertUnorderedList", "Маркированный список", <List size={14} />)}
              {btn("insertOrderedList", "Нумерованный список", <ListOrdered size={14} />)}
              <button type="button" disabled={disabled} className={tool} title="Цитата" aria-label="Цитата" onMouseDown={e => { e.preventDefault(); captureSelection(); }} onClick={() => exec("formatBlock", "blockquote")}><Quote size={14} /></button>
            </div>
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <div className="flex items-center gap-0.5" role="group" aria-label="Вставка">
              <button type="button" disabled={disabled} aria-expanded={linkOpen} className={`${tool} ${linkOpen ? toolActive : ""}`} title="Ссылка" aria-label="Ссылка" onMouseDown={e => { e.preventDefault(); openLinkDialog(); }}><LinkIcon size={14} /></button>
              <button type="button" disabled={disabled} className={tool} title="Вставить изображение" aria-label="Вставить изображение" onMouseDown={e => { e.preventDefault(); fileRef.current?.click(); }}><ImageIcon size={14} /></button>
              <button type="button" disabled={disabled} className={tool} title="Очистить форматирование" aria-label="Очистить форматирование" onMouseDown={e => { e.preventDefault(); captureSelection(); }} onClick={() => { exec("removeFormat"); exec("formatBlock", "div"); }}><Eraser size={14} /></button>
            </div>
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <div className="flex items-center gap-0.5" role="group" aria-label="История">
              <button type="button" disabled={disabled} className={tool} title="Отменить" aria-label="Отменить" onMouseDown={e => { e.preventDefault(); captureSelection(); }} onClick={() => exec("undo")}><Undo2 size={14} /></button>
              <button type="button" disabled={disabled} className={tool} title="Повторить" aria-label="Повторить" onMouseDown={e => { e.preventDefault(); captureSelection(); }} onClick={() => exec("redo")}><Redo2 size={14} /></button>
            </div>
          </>
        ) : (
          <span className="px-1 text-[11px] text-[var(--muted)]">Обычный текст</span>
        )}
        <button type="button" disabled={disabled} className={tool + " ml-auto"} title={mode === "rich" ? "Переключить на обычный текст" : "Включить форматирование"} aria-label={mode === "rich" ? "Переключить на обычный текст" : "Включить форматирование"} onClick={switchMode}>
          {mode === "rich" ? <><Code2 size={14} /><span className="hidden sm:inline">Текст</span></> : <><Eye size={14} /><span className="hidden sm:inline">Формат</span></>}
        </button>
      </div>}
      {showToolbar && linkOpen && (
        <form className="flex flex-wrap items-center gap-1.5 border-b border-[var(--border)] bg-[var(--surface)] px-2 py-1.5" onSubmit={e => { e.preventDefault(); applyLink(); }}>
          <label htmlFor="html-editor-link" className="text-[11px] text-[var(--muted)]">Адрес</label>
          <input ref={linkInputRef} id="html-editor-link" value={linkUrl} onChange={e => { setLinkUrl(e.target.value); setLinkError(""); }} placeholder="https://…" aria-invalid={!!linkError} className="h-7 min-w-40 flex-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 text-xs text-[var(--text)]" onKeyDown={e => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setLinkOpen(false); setLinkError(""); } }} />
          <button type="submit" className="flex h-7 items-center gap-1 rounded bg-[var(--accent)] px-2 text-xs text-[var(--on-accent)]"><Check size={12} />Вставить</button>
          <button type="button" aria-label="Отменить ссылку" onClick={() => { setLinkOpen(false); setLinkError(""); }} className="flex h-7 items-center rounded px-1.5 text-[var(--muted)] hover:bg-[var(--hover)]"><X size={13} /></button>
          {linkError && <p role="alert" className="w-full text-[11px] text-[var(--error)]">{linkError}</p>}
        </form>
      )}
      {mode === "rich" ? (
        <div
          ref={editorRef}
          role="textbox"
          aria-multiline="true"
          aria-label={ariaLabel}
          contentEditable={!disabled}
          suppressContentEditableWarning
          data-placeholder={placeholder}
          onInput={() => { emitRich(); captureSelection(); }}
          onKeyUp={captureSelection}
          onMouseUp={captureSelection}
          onFocus={captureSelection}
          onKeyDown={e => {
            if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
            const key = e.key.toLowerCase();
            if (key === "b" || key === "i" || key === "u") {
              e.preventDefault();
              exec(key === "b" ? "bold" : key === "i" ? "italic" : "underline");
            }
          }}
          onBlur={() => {
            const el = editorRef.current;
            if (!el) return;
            const clean = sanitizeHtml(el.innerHTML);
            if (clean !== el.innerHTML) {
              el.innerHTML = clean;
              emitRich();
            }
          }}
          onPaste={onPaste}
          className={`rich-editor w-full overflow-y-auto whitespace-pre-wrap break-words bg-transparent px-3 py-2.5 text-sm leading-6 text-[var(--text)] outline-none ${minHeightClass} ${compact ? "max-h-40" : ""}`}
        />
      ) : (
        <textarea
          ref={plainRef}
          aria-label={ariaLabel}
          value={plain}
          rows={compact ? 3 : undefined}
          onChange={e => { setPlain(e.target.value); emitPlain(e.target.value); }}
          placeholder={placeholder}
          className={`w-full bg-transparent px-3 py-2.5 text-sm leading-6 text-[var(--text)] outline-none ${minHeightClass} ${compact ? "max-h-40 resize-none overflow-y-auto" : "resize-y"}`}
        />
      )}
      <input ref={fileRef} type="file" accept="image/*" hidden onChange={e => { insertImageFile(e.target.files); e.target.value = ""; }} />
    </div>
  );
}
