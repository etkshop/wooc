"use client";

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type SearchSource = { filename: string; kind: string; folder: string; validity: number; uid: number; accountKey: string; excerpt?: string; locator?: Record<string, unknown> };
type SearchItem = { account_key: string; login: string; header: { local_id?: number; folder?: string; validity?: number; uid?: number; subject?: string; sender?: string; date?: string; [key: string]: unknown } };
type SearchResult = {
  query: string;
  answer: string;
  interpreted: { query: string; explanation: string[]; caveats: string[]; filters: Record<string, unknown> };
  items: SearchItem[];
  crmOrganizations?: { id: number; inn: string; name: string | null }[];
  crmContacts?: { id: number; email: string; name: string | null }[];
  sources: SearchSource[];
  facts: string[];
  hypotheses: string[];
  caveats: string[];
  provider: string;
  model: string;
  cached: boolean;
  paidModelUsed: boolean;
};
type HistoryRow = { id: number; query: string; createdAt: number; answer: string };

export default function AiSearchPanel({
  open, accounts, onClose, onOpenEmail,
}: {
  open: boolean;
  accounts: { host: string; port: number; login: string }[];
  onClose: () => void;
  onOpenEmail: (login: string, header: SearchItem["header"]) => void;
}) {
  const [query, setQuery] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<SearchResult | null>(null);
  const [history, setHistory] = useState<HistoryRow[]>([]);

  const loadHistory = useCallback(async () => {
    try { setHistory(await invoke<HistoryRow[]>("ai_search_history_list", { limit: 20 })); }
    catch { setHistory([]); }
  }, []);

  useEffect(() => { if (open) { setError(""); void loadHistory(); } }, [open, loadHistory]);

  const runSearch = async (text?: string) => {
    const q = (text ?? query).trim();
    if (!q || loading) return;
    setQuery(q); setLoading(true); setError("");
    try {
      const found = await invoke<SearchResult>("ai_search_mail", { accounts, query: q, limit: 30 });
      setResult(found);
      void loadHistory();
    } catch (cause) { setError(String(cause)); }
    finally { setLoading(false); }
  };

  const openSource = (source: SearchSource) => {
    const login = accounts.find(account => JSON.stringify([account.host, account.port, account.login]) === source.accountKey)?.login;
    const item = result?.items.find(entry => entry.login === login && entry.header.folder === source.folder && entry.header.validity === source.validity && entry.header.uid === source.uid);
    if (item) onOpenEmail(item.login, item.header);
  };

  const deleteHistory = async (id: number) => {
    try { await invoke("ai_search_history_delete", { id }); await loadHistory(); } catch (cause) { setError(String(cause)); }
  };
  const clearHistory = async () => {
    try { await invoke("ai_search_history_clear"); await loadHistory(); } catch (cause) { setError(String(cause)); }
  };

  if (!open) return null;
  return <aside className="fixed bottom-3 right-3 z-[80] flex max-h-[86vh] w-[min(560px,95vw)] flex-col rounded-lg border border-[var(--border)] bg-[var(--surface)] text-xs shadow-[var(--elevation)]" aria-label="AI-поиск">
    <header className="flex items-center gap-2 border-b border-[var(--border)] p-3">
      <h2 className="flex-1 text-sm font-semibold">AI-поиск по почте и документам</h2>
      <button type="button" onClick={onClose} className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]" aria-label="Закрыть AI-поиск">Закрыть</button>
    </header>
    <div className="flex items-center gap-2 border-b border-[var(--border)] p-2">
      <input aria-label="Естественно-языковой запрос" className="min-w-0 flex-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-2 text-sm text-[var(--text)]" placeholder="Например: непрочитанные счета с вложениями за последние 7 дней" value={query} disabled={loading} onChange={event => setQuery(event.target.value)} onKeyDown={event => { if (event.key === "Enter") { event.preventDefault(); void runSearch(); } }} />
      <button type="button" disabled={loading || !query.trim()} onClick={() => void runSearch()} className="rounded bg-[var(--accent)] px-3 py-2 text-sm text-[var(--on-accent)] disabled:opacity-50">{loading ? "Поиск…" : "Найти"}</button>
    </div>
    <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3">
      {error && <p role="alert" className="rounded border border-[var(--border)] p-2 text-[var(--error)]">{error}</p>}
      {result && <>
        <section aria-label="Аналитический ответ">
          <div className="mb-1 flex flex-wrap items-center gap-2 text-[10px] text-[var(--muted)]"><span className="font-medium text-[var(--text)]">Ответ</span><span>{result.provider} · {result.model}{result.cached ? " · из кеша" : ""}{result.paidModelUsed ? " · аналитическая модель" : ""}</span></div>
          <p className="whitespace-pre-wrap break-words text-[13px]">{result.answer}</p>
          {result.interpreted.explanation.length > 0 && <p className="mt-1 text-[11px] text-[var(--muted)]">Интерпретация: {result.interpreted.explanation.join("; ")}</p>}
        </section>
        {result.caveats.length > 0 && <section aria-label="Ограничения"><div className="mb-1 font-medium text-[var(--warning)]">Ограничения</div>{result.caveats.map((caveat, index) => <p key={index} className="text-[11px] text-[var(--muted)]">{caveat}</p>)}</section>}
        <section aria-label="Факты"><div className="mb-1 font-medium">Факты</div>{result.facts.map((fact, index) => <p key={index} className="text-[11px] text-[var(--text-secondary)]">{fact}</p>)}</section>
        <section aria-label="Предположения"><div className="mb-1 font-medium">Предположения</div>{result.hypotheses.map((item, index) => <p key={index} className="text-[11px] text-[var(--muted)]">{item}</p>)}</section>
        {result.items.length > 0 && <section aria-label="Найденные письма"><div className="mb-1 font-medium">Письма ({result.items.length})</div>{result.items.map((item, index) => <button key={`${item.account_key}-${item.header.local_id ?? index}`} type="button" onClick={() => onOpenEmail(item.login, item.header)} className="mb-1 block w-full rounded border border-[var(--border)] p-2 text-left hover:bg-[var(--hover)]"><div className="truncate font-medium">{item.header.subject || "Без темы"}</div><div className="truncate text-[11px] text-[var(--muted)]">{item.header.sender} · {item.header.date}</div></button>)}</section>}
        {result.sources.length > 0 && <section aria-label="Источники"><div className="mb-1 font-medium">Источники в документах ({result.sources.length})</div>{result.sources.map((source, index) => <button key={index} type="button" disabled={!result.items.some(item => String(source.accountKey).includes(item.login) && item.header.folder === source.folder && item.header.validity === source.validity && item.header.uid === source.uid)} onClick={() => openSource(source)} className="mb-1 block w-full rounded border border-[var(--border)] p-2 text-left hover:bg-[var(--hover)] disabled:cursor-default disabled:opacity-70"><div className="truncate font-medium">{source.filename} <span className="text-[var(--muted)]">({source.kind})</span></div>{source.excerpt && <div className="line-clamp-2 break-words text-[11px] text-[var(--muted)]">{source.excerpt}</div>}</button>)}</section>}
        {(result.crmOrganizations?.length || result.crmContacts?.length) ? <section aria-label="CRM"><div className="mb-1 font-medium">CRM</div>{[...(result.crmOrganizations ?? []).map(org => `Организация: ${org.name ?? "ИНН " + org.inn}`), ...(result.crmContacts ?? []).map(contact => `Контакт: ${contact.name ?? contact.email}`)].map((line, index) => <p key={index} className="text-[11px] text-[var(--muted)]">{line}</p>)}</section> : null}
      </>}
      <section aria-label="История AI-поиска">
        <div className="mb-1 flex items-center gap-2"><span className="font-medium">История запросов</span>{history.length > 0 && <button type="button" onClick={() => void clearHistory()} className="ml-auto text-[11px] text-[var(--muted)] underline">Очистить</button>}</div>
        {history.length === 0 ? <p className="text-[11px] text-[var(--muted)]">История пуста</p> : history.map(row => <div key={row.id} className="mb-1 flex items-center gap-1 rounded border border-[var(--border)] p-1.5"><button type="button" className="min-w-0 flex-1 truncate text-left" title={row.answer} onClick={() => void runSearch(row.query)}>{row.query}</button><button type="button" aria-label={`Удалить запрос ${row.query}`} className="rounded px-1 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={() => void deleteHistory(row.id)}>×</button></div>)}
      </section>
    </div>
    <footer className="border-t border-[var(--border)] p-2 text-[10px] text-[var(--muted)]">Запросы выполняются локальным SQLite/FTS/документным поиском; модель получает только ограниченные релевантные источники. Произвольный SQL не выполняется, цены/наличие/статус оплаты не выдумываются.</footer>
  </aside>;
}
