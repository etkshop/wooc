"use client";

import { useEffect, useRef, useState } from "react";
import {
  Bold, Italic, Underline, Strikethrough, AlignLeft, AlignCenter, AlignRight,
  List, ListOrdered, Link as LinkIcon, Quote, Image as ImageIcon, Eraser, Undo2, Redo2, Code2, Eye,
} from "lucide-react";
import { htmlToText, sanitizeHtml, textToHtml } from "./sanitize";

interface HtmlEditorProps {
  html: string;
  onChange: (html: string, text: string) => void;
  placeholder?: string;
  minHeightClass?: string;
  ariaLabel?: string;
  disabled?: boolean;
  compact?: boolean;
}

const tool = "flex h-7 min-w-7 items-center justify-center gap-1 rounded px-1.5 text-xs text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]";

export default function HtmlEditor({
  html,
  onChange,
  placeholder = "Напишите сообщение…",
  minHeightClass = "min-h-48",
  ariaLabel = "Текст письма",
  disabled = false,
  compact = false,
}: HtmlEditorProps) {
  const [mode, setMode] = useState<"rich" | "plain">("rich");
  const [plain, setPlain] = useState("");
  const editorRef = useRef<HTMLDivElement>(null);
  const lastEmitted = useRef<string | null>(null);
  const plainValueRef = useRef<string>("");
  const fileRef = useRef<HTMLInputElement>(null);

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

  function exec(command: string, value?: string) {
    if (disabled) return;
    editorRef.current?.focus();
    document.execCommand(command, false, value);
    emitRich();
  }

  function insertLink() {
    const url = window.prompt("Адрес ссылки (https://…)");
    if (!url) return;
    if (!/^(https?:|mailto:|tel:)/i.test(url.trim())) {
      window.alert("Допустимы только http(s), mailto и tel ссылки.");
      return;
    }
    exec("createLink", url.trim());
  }

  function insertImageFile(files: FileList | null) {
    const file = files?.[0];
    if (!file) return;
    if (!file.type.startsWith("image/") || file.size > 2 * 1024 * 1024) {
      window.alert("Выберите изображение до 2 МБ.");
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
      onChange(textToHtml(text), text);
    } else {
      const text = plainValueRef.current;
      const nextHtml = textToHtml(text);
      lastEmitted.current = null;
      setMode("rich");
      onChange(nextHtml, text);
    }
  };

  return (
    <div className="rounded-md border border-[var(--border)] bg-[var(--input)]">
      <div className="flex flex-wrap items-center gap-0.5 border-b border-[var(--border)] px-2 py-1">
        {mode === "rich" ? (
          <>
            <button type="button" className={tool} title="Жирный (Ctrl+B)" onMouseDown={e => e.preventDefault()} onClick={() => exec("bold")}><Bold size={14} /></button>
            <button type="button" className={tool} title="Курсив (Ctrl+I)" onMouseDown={e => e.preventDefault()} onClick={() => exec("italic")}><Italic size={14} /></button>
            <button type="button" className={tool} title="Подчёркнутый (Ctrl+U)" onMouseDown={e => e.preventDefault()} onClick={() => exec("underline")}><Underline size={14} /></button>
            <button type="button" className={tool} title="Зачёркнутый" onMouseDown={e => e.preventDefault()} onClick={() => exec("strikeThrough")}><Strikethrough size={14} /></button>
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <select aria-label="Размер текста" title="Размер текста" className="h-7 rounded bg-transparent px-1 text-xs text-[var(--muted)]" onChange={e => { exec("fontSize", e.target.value); e.target.value = ""; }}>
              <option value="">Размер</option>
              <option value="2">Мелкий</option>
              <option value="3">Обычный</option>
              <option value="4">Крупный</option>
              <option value="5">Большой</option>
              <option value="6">Очень большой</option>
            </select>
            <input type="color" aria-label="Цвет текста" title="Цвет текста" defaultValue="#e8e9ef" className="h-6 w-6 cursor-pointer rounded border-0 bg-transparent p-0" onChange={e => exec("foreColor", e.target.value)} />
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <button type="button" className={tool} title="По левому краю" onMouseDown={e => e.preventDefault()} onClick={() => exec("justifyLeft")}><AlignLeft size={14} /></button>
            <button type="button" className={tool} title="По центру" onMouseDown={e => e.preventDefault()} onClick={() => exec("justifyCenter")}><AlignCenter size={14} /></button>
            <button type="button" className={tool} title="По правому краю" onMouseDown={e => e.preventDefault()} onClick={() => exec("justifyRight")}><AlignRight size={14} /></button>
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <button type="button" className={tool} title="Маркированный список" onMouseDown={e => e.preventDefault()} onClick={() => exec("insertUnorderedList")}><List size={14} /></button>
            <button type="button" className={tool} title="Нумерованный список" onMouseDown={e => e.preventDefault()} onClick={() => exec("insertOrderedList")}><ListOrdered size={14} /></button>
            <button type="button" className={tool} title="Ссылка" onMouseDown={e => e.preventDefault()} onClick={insertLink}><LinkIcon size={14} /></button>
            <button type="button" className={tool} title="Цитата" onMouseDown={e => e.preventDefault()} onClick={() => exec("formatBlock", "blockquote")}><Quote size={14} /></button>
            <button type="button" className={tool} title="Вставить изображение" onMouseDown={e => e.preventDefault()} onClick={() => fileRef.current?.click()}><ImageIcon size={14} /></button>
            <button type="button" className={tool} title="Очистить форматирование" onMouseDown={e => e.preventDefault()} onClick={() => { exec("removeFormat"); exec("formatBlock", "div"); }}><Eraser size={14} /></button>
            <span className="mx-0.5 h-4 w-px bg-[var(--border)]" />
            <button type="button" className={tool} title="Отменить" onMouseDown={e => e.preventDefault()} onClick={() => exec("undo")}><Undo2 size={14} /></button>
            <button type="button" className={tool} title="Повторить" onMouseDown={e => e.preventDefault()} onClick={() => exec("redo")}><Redo2 size={14} /></button>
          </>
        ) : (
          <span className="px-1 text-[11px] text-[var(--muted)]">Обычный текст</span>
        )}
        <button type="button" className={tool + " ml-auto"} title={mode === "rich" ? "Переключить на обычный текст" : "Включить форматирование"} onClick={switchMode}>
          {mode === "rich" ? <><Code2 size={14} />Обычный текст</> : <><Eye size={14} />Форматированный</>}
        </button>
      </div>
      {mode === "rich" ? (
        <div
          ref={editorRef}
          role="textbox"
          aria-multiline="true"
          aria-label={ariaLabel}
          contentEditable={!disabled}
          suppressContentEditableWarning
          data-placeholder={placeholder}
          onInput={emitRich}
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
          className={`rich-editor w-full resize-y overflow-y-auto bg-transparent px-3 py-3 text-sm leading-6 text-[var(--text)] outline-none ${compact ? "max-h-60" : "max-h-[45vh]"} ${minHeightClass}`}
        />
      ) : (
        <textarea
          aria-label={ariaLabel}
          value={plain}
          onChange={e => { setPlain(e.target.value); emitPlain(e.target.value); }}
          placeholder={placeholder}
          className={`w-full resize-y bg-transparent px-3 py-3 text-sm leading-6 text-[var(--text)] outline-none ${compact ? "max-h-60" : "max-h-[45vh]"} ${minHeightClass}`}
        />
      )}
      <input ref={fileRef} type="file" accept="image/*" hidden onChange={e => { insertImageFile(e.target.files); e.target.value = ""; }} />
    </div>
  );
}
