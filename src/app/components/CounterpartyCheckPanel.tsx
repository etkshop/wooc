"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { createLatestRequestGuard } from "../customerProfileRequests";

type Source = { id: string; kind: string; title: string; url: string | null; fetchedAt: number; expiresAt: number; stale: boolean; citationConfirmed: boolean; excerpt?: string | null };
type FinanceRow = { year: number | null; revenue: number | null; profit: number | null; expense: number | null; assets: number | null; employees: number | null; currency?: string; origin?: string; sourceIds?: string[] };
type CalcRow = { year: number | null; revenueGrowthPercent: number | null; profitGrowthPercent: number | null; profitMarginPercent: number | null; currency?: string };
type Legal = { status?: string | null; registrationDate?: string | null; director?: string | null; directorPost?: string | null; liquidationDate?: string | null; actualityDate?: string | null; employees?: number | null; address?: string | null; website?: string | null; description?: string | null; okved?: { code?: string; name?: string | null }[]; sourceIds?: string[] };
type Risk = { code?: string; title?: string | null; description?: string | null; severity?: string; confirmed?: boolean; sourceIds?: string[]; date?: string | null; amount?: number | null };
type Commercial = { confirmedFacts?: { text?: string }[]; description?: string | null; hypotheses?: { text?: string; basis?: string; confirmed?: boolean; sourceIds?: string[] }[]; equipmentNeeds?: { group?: string; text?: string; basis?: string }[]; cooperationDirections?: { text?: string; basis?: string }[]; recommendations?: string[] };
type Report = {
  reportId: number;
  organization: { id: number; inn: string; kpp: string | null; ogrn: string | null; name: string | null; shortName: string | null; website: string | null };
  checkedAt: number;
  expiresAt: number;
  ttlDays: number;
  cacheStatus: "fresh" | "stale";
  status: "complete" | "partial" | "local_only";
  facts: { legal: Legal; finance: FinanceRow[]; calculations: CalcRow[]; courts: Risk[]; bankruptcy: Risk[]; unreliableInfo: Risk[]; risks: Risk[]; contradictions: string[]; missing: string[] };
  sources: Source[];
  commercial: Commercial;
  ai: { used: boolean; provider: string | null; model: string | null; cached: boolean; paidModelUsed: boolean; webSearchUsed: boolean; webSearchCost: { estimatedCostRub?: number; basis?: string; maxResults?: number } | null; usage?: { promptTokens?: number; completionTokens?: number; totalTokens?: number }; limitations?: string[] };
  limitations: string[];
  disclaimer: string;
};
type HistoryItem = { reportId: number; checkedAt: number; expiresAt: number; status: string; provider: string | null; model: string | null; webSearchUsed: boolean };
type Response = { report: Report | null; history: HistoryItem[]; cachedReport?: boolean };

const STATUS_LABEL: Record<string, string> = { complete: "Полная проверка", partial: "Частичные данные", local_only: "Только локальные данные" };
const SEVERITY_LABEL: Record<string, string> = { high: "Высокий", medium: "Средний", low: "Низкий", unknown: "Неизвестно" };
const SEVERITY_CLASS: Record<string, string> = {
  high: "border-[var(--error)] text-[var(--error)]",
  medium: "border-[var(--warning)] text-[var(--warning)]",
  low: "border-[var(--border)] text-[var(--muted)]",
  unknown: "border-[var(--border)] text-[var(--muted)]",
};

const fmtDate = (unix: number | null | undefined) => unix ? new Date(unix * 1000).toLocaleString("ru-RU") : "—";
const fmtMoney = (value: number | null | undefined) => value == null ? "—" : `${value.toLocaleString("ru-RU", { maximumFractionDigits: 0 })} ₽`;
const fmtNumber = (value: number | null | undefined) => value == null ? "—" : value.toLocaleString("ru-RU", { maximumFractionDigits: 1 });

function FinanceChart({ rows }: { rows: FinanceRow[] }) {
  const points = rows.filter(row => row.year != null || row.revenue != null || row.profit != null);
  const usable = points.filter(row => row.year != null);
  if (!usable.length) return <p className="text-[var(--muted)]">Нет годовых данных для графика. Отсутствие данных не означает отсутствие риска.</p>;
  const max = Math.max(1, ...usable.flatMap(row => [Math.max(0, row.revenue ?? 0), Math.max(0, row.profit ?? 0)]));
  const width = Math.max(300, usable.length * 76);
  const height = 150;
  const groupWidth = width / usable.length;
  const barWidth = Math.max(8, Math.min(22, groupWidth / 3));
  const y = (value: number) => height - 28 - Math.round((Math.max(0, value) / max) * (height - 44));
  return <div className="overflow-x-auto">
    <svg role="img" aria-label="Финансовая динамика по годам" viewBox={`0 0 ${width} ${height}`} width={width} height={height} className="min-w-full">
      <line x1="4" y1={height - 28} x2={width - 4} y2={height - 28} stroke="var(--border)" />
      {usable.map((row, index) => {
        const x0 = index * groupWidth + groupWidth / 2;
        const revenue = row.revenue ?? 0;
        const profit = row.profit ?? 0;
        const yr = y(revenue);
        const yp = y(profit);
        return <g key={row.year}>
          <rect x={x0 - barWidth - 1} y={yr} width={barWidth} height={Math.max(0, height - 28 - yr)} rx="2" fill="#2563eb" opacity={revenue > 0 ? 0.9 : 0.2}><title>{`${row.year}: выручка ${fmtMoney(row.revenue)}`}</title></rect>
          <rect x={x0 + 1} y={yp} width={barWidth} height={Math.max(0, height - 28 - yp)} rx="2" fill="#16a34a" opacity={profit > 0 ? 0.9 : 0.2}><title>{`${row.year}: прибыль ${fmtMoney(row.profit)}`}</title></rect>
          <text x={x0} y={height - 9} textAnchor="middle" fontSize="10" fill="var(--muted)">{row.year}</text>
        </g>;
      })}
    </svg>
    <div className="mt-1 flex gap-3 text-[10px] text-[var(--muted)]"><span className="inline-flex items-center gap-1"><span className="inline-block h-2 w-2 rounded-sm bg-[#2563eb]" />Выручка</span><span className="inline-flex items-center gap-1"><span className="inline-block h-2 w-2 rounded-sm bg-[#16a34a]" />Прибыль</span><span>Локальный расчёт по доступным данным; валюта — RUB (если не указано иное).</span></div>
  </div>;
}

export default function CounterpartyCheckPanel({ orgId, onError }: { orgId: number; onError: (message: string) => void }) {
  const [data, setData] = useState<Response>({ report: null, history: [] });
  const [loading, setLoading] = useState(true);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState("");
  const [cachedNotice, setCachedNotice] = useState("");
  const requestRef = useRef(createLatestRequestGuard());
  const checkRef = useRef(createLatestRequestGuard());
  const checkingRef = useRef(false);

  const load = useCallback(async (reportId?: number | null) => {
    const request = requestRef.current.begin();
    setLoading(true);
    setError("");
    try {
      const response = await invoke<Response>("counterparty_get_report", { organizationId: orgId, reportId: reportId ?? null });
      if (!requestRef.current.isCurrent(request)) return;
      setData(response);
    } catch (cause) {
      if (!requestRef.current.isCurrent(request)) return;
      const message = String(cause);
      setError(message);
      onError(message);
    } finally { if (requestRef.current.isCurrent(request)) setLoading(false); }
  }, [orgId, onError]);

  useEffect(() => {
    setCachedNotice("");
    checkingRef.current = false;
    setChecking(false);
    void load(null);
    return () => { requestRef.current.cancel(); checkRef.current.cancel(); checkingRef.current = false; };
  }, [load]);

  const runCheck = async (force: boolean) => {
    if (checkingRef.current) return;
    checkingRef.current = true;
    const request = checkRef.current.begin();
    setChecking(true);
    setError("");
    setCachedNotice("");
    try {
      const response = await invoke<Response>("counterparty_check", { organizationId: orgId, force });
      if (!checkRef.current.isCurrent(request)) return;
      setData(response);
      if (response.cachedReport) setCachedNotice("Возвращён сохранённый актуальный отчёт без нового сетевого запроса.");
    } catch (cause) {
      if (!checkRef.current.isCurrent(request)) return;
      const message = String(cause);
      setError(message);
      onError(message);
    } finally {
      if (checkRef.current.isCurrent(request)) {
        checkingRef.current = false;
        setChecking(false);
      }
    }
  };

  const report = data.report;
  const sourcesById = useMemo(() => {
    const map: Record<string, Source> = {};
    for (const source of report?.sources ?? []) map[source.id] = source;
    return map;
  }, [report]);

  const renderSources = (ids?: string[]) => {
    if (!ids?.length) return null;
    return <span className="inline-flex flex-wrap gap-1">{ids.map(id => {
      const source = sourcesById[id];
      if (!source) return <span key={id} className="rounded border border-[var(--border)] px-1 text-[10px] text-[var(--muted)]">{id}</span>;
      return source.citationConfirmed && source.url
        ? <a key={id} href={source.url} target="_blank" rel="noopener noreferrer" className="rounded border border-[var(--border)] px-1 text-[10px] text-[var(--accent)] underline" title={`${source.title} · получено ${fmtDate(source.fetchedAt)}`}>{id}</a>
        : <span key={id} className="rounded border border-[var(--border)] px-1 text-[10px] text-[var(--muted)]" title={`${source.title} · получено ${fmtDate(source.fetchedAt)}`}>{id}</span>;
    })}</span>;
  };

  if (loading && !report) return <p className="text-[var(--muted)]">Загрузка сохранённого отчёта…</p>;

  return <div className="space-y-3">
    <div className="flex flex-wrap items-center gap-2 rounded border border-[var(--border)] bg-[var(--surface)] p-2">
      <button type="button" disabled={checking} onClick={() => void runCheck(false)} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">{checking ? "Проверка…" : "Проверить контрагента"}</button>
      {report && <button type="button" disabled={checking} onClick={() => void runCheck(true)} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">Обновить вручную</button>}
      {report && <span className="ml-auto text-[11px] text-[var(--muted)]">Проверено: {fmtDate(report.checkedAt)} · Актуально до: {fmtDate(report.expiresAt)}</span>}
    </div>
    {cachedNotice && <p role="status" className="text-[11px] text-[var(--muted)]">{cachedNotice}</p>}
    {error && <p role="alert" className="text-[var(--error)]">{error}</p>}
    {!report && !checking && <p className="rounded border border-dashed border-[var(--border)] p-3 text-[var(--muted)]">Сохранённого отчёта пока нет. Нажмите «Проверить контрагента»: проверка выполнится локально по карточке и кэшу DaData, а веб-поиск — только при отдельном согласии и доступности. Ранее сохранённые отчёты открываются без интернета.</p>}

    {report && <>
      <div className="flex flex-wrap items-center gap-2">
        <span className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px]">{STATUS_LABEL[report.status] ?? report.status}</span>
        <span className={`rounded border px-1.5 py-0.5 text-[10px] ${report.cacheStatus === "fresh" ? "border-[var(--border)] text-[var(--muted)]" : "border-[var(--warning)] text-[var(--warning)]"}`}>{report.cacheStatus === "fresh" ? "Актуально" : "Данные устарели"}</span>
        {report.ai?.used && <span className="text-[10px] text-[var(--muted)]">AI: {report.ai.provider} · {report.ai.model}{report.ai.cached ? " · из кеша" : ""}{report.ai.paidModelUsed ? " · платная/аналитическая модель" : ""}</span>}
        {report.ai?.webSearchUsed && <span className="text-[10px] text-[var(--muted)]">Веб-поиск: {fmtNumber(report.ai.webSearchCost?.estimatedCostRub ?? 0)} ₽ оценочно{report.ai.webSearchCost?.maxResults ? ` · результатов до ${report.ai.webSearchCost.maxResults}` : ""}</span>}
      </div>

      {report.limitations?.length > 0 && <section className="rounded border border-[var(--warning)] p-2" aria-label="Ограничения проверки">
        <h4 className="mb-1 font-medium text-[var(--warning)]">Ограничения и доступность источников</h4>
        <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-[var(--text-secondary)]">{report.limitations.map((line, index) => <li key={index}>{line}</li>)}</ul>
      </section>}

      <section className="rounded border border-[var(--border)] p-2" aria-label="Юридические сведения">
        <h3 className="mb-1.5 font-medium">Юридические сведения</h3>
        <div className="grid grid-cols-1 gap-x-4 gap-y-1 sm:grid-cols-2">
          <div><span className="text-[var(--muted)]">Статус: </span>{report.facts.legal.status ?? "нет данных"}</div>
          <div><span className="text-[var(--muted)]">Дата регистрации: </span>{report.facts.legal.registrationDate ?? "нет данных"}</div>
          <div><span className="text-[var(--muted)]">Руководитель: </span>{report.facts.legal.director ?? "нет данных"}{report.facts.legal.directorPost ? ` (${report.facts.legal.directorPost})` : ""}</div>
          <div><span className="text-[var(--muted)]">Численность: </span>{report.facts.legal.employees != null ? fmtNumber(report.facts.legal.employees) : "нет данных"}</div>
          <div className="sm:col-span-2"><span className="text-[var(--muted)]">Адрес: </span>{report.facts.legal.address ?? "нет данных"}</div>
          <div><span className="text-[var(--muted)]">Сайт: </span>{report.facts.legal.website ? <a className="underline" href={report.facts.legal.website} target="_blank" rel="noopener noreferrer">{report.facts.legal.website}</a> : "нет данных"}</div>
          <div><span className="text-[var(--muted)]">Актуальность данных: </span>{report.facts.legal.actualityDate ?? "не указана"}</div>
        </div>
        {report.facts.legal.description && <p className="mt-2"><span className="text-[var(--muted)]">Описание: </span>{report.facts.legal.description}</p>}
        {(report.facts.legal.okved?.length ?? 0) > 0 && <div className="mt-2"><div className="text-[var(--muted)]">Виды деятельности (ОКВЭД):</div><ul className="mt-0.5 space-y-0.5">{report.facts.legal.okved!.map((item, index) => <li key={`${item.code}-${index}`}>{item.code}{item.name ? ` — ${item.name}` : ""}</li>)}</ul></div>}
        <div className="mt-1 text-[10px] text-[var(--muted)]">Источники: {renderSources(report.facts.legal.sourceIds)}</div>
      </section>

      <section className="rounded border border-[var(--border)] p-2" aria-label="Финансовые показатели">
        <h3 className="mb-1.5 font-medium">Финансовые показатели по годам</h3>
        <FinanceChart rows={report.facts.finance} />
        {(report.facts.finance?.length ?? 0) > 0 && <div className="mt-2 overflow-x-auto">
          <table className="w-full min-w-[520px] border-collapse text-[11px]">
            <thead><tr className="border-b border-[var(--border)] text-left text-[var(--muted)]"><th className="py-1 pr-2">Год</th><th className="py-1 pr-2">Выручка</th><th className="py-1 pr-2">Прибыль</th><th className="py-1 pr-2">Расходы</th><th className="py-1 pr-2">Активы</th><th className="py-1 pr-2">Сотрудники</th><th className="py-1 pr-2">Изменение выручки</th><th className="py-1">Маржа</th></tr></thead>
            <tbody>{report.facts.finance.map((row, index) => {
              const calc = report.facts.calculations?.[index];
              return <tr key={`${row.year}-${index}`} className="border-b border-[var(--border)]"><td className="py-1 pr-2">{row.year ?? "н/д"}{row.origin === "web" ? " · веб" : row.origin === "dadata" ? " · DaData" : ""}</td><td className="py-1 pr-2">{fmtMoney(row.revenue)}</td><td className="py-1 pr-2">{fmtMoney(row.profit)}</td><td className="py-1 pr-2">{fmtMoney(row.expense)}</td><td className="py-1 pr-2">{fmtMoney(row.assets)}</td><td className="py-1 pr-2">{row.employees != null ? fmtNumber(row.employees) : "—"}</td><td className="py-1 pr-2">{calc?.revenueGrowthPercent != null ? `${calc.revenueGrowthPercent > 0 ? "+" : ""}${fmtNumber(calc.revenueGrowthPercent)}%` : "—"}</td><td className="py-1">{calc?.profitMarginPercent != null ? `${fmtNumber(calc.profitMarginPercent)}%` : "—"}</td></tr>;
            })}</tbody>
          </table>
        </div>}
        {(report.facts.finance?.length ?? 0) === 0 && <p className="mt-1 text-[var(--muted)]">Финансовые показатели в доступных источниках не найдены. Это не означает их отсутствие или отсутствие риска.</p>}
        <p className="mt-1 text-[10px] text-[var(--muted)]">Расчёты динамики и маржи выполнены локально; пустые значения не подменяются нулями.</p>
      </section>

      <section className="rounded border border-[var(--border)] p-2" aria-label="Риски и противоречия">
        <h3 className="mb-1.5 font-medium">Факторы риска, суды, банкротство и противоречия</h3>
        <div className="space-y-1">{report.facts.risks.map((risk, index) => <div key={`${risk.code}-${index}`} className="flex flex-wrap items-start gap-2 rounded border border-[var(--border)] p-1.5">
          <span className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] ${SEVERITY_CLASS[risk.severity ?? "unknown"]}`}>{SEVERITY_LABEL[risk.severity ?? "unknown"]}</span>
          <div className="min-w-0 flex-1"><span className="font-medium">{risk.title ?? risk.code ?? "Фактор риска"}</span>{risk.description ? <span className="block text-[11px] text-[var(--text-secondary)]">{risk.description}</span> : null}{risk.date || risk.amount != null ? <span className="block text-[10px] text-[var(--muted)]">{[risk.date, risk.amount != null ? fmtMoney(risk.amount) : ""].filter(Boolean).join(" · ")}</span> : null}</div>
          <span className="shrink-0 text-[10px] text-[var(--muted)]">{risk.confirmed === false ? "не подтверждено" : "подтверждено"}</span>
          {renderSources(risk.sourceIds)}
        </div>)}</div>
        {report.facts.courts.length > 0 && <div className="mt-2"><div className="text-[var(--muted)]">Судебные споры:</div><ul className="mt-0.5 list-disc space-y-0.5 pl-4">{report.facts.courts.map((item, index) => <li key={index}>{item.title ?? "Спор"}{item.description ? ` — ${item.description}` : ""} {renderSources(item.sourceIds)}</li>)}</ul></div>}
        {report.facts.bankruptcy.length > 0 && <div className="mt-2"><div className="text-[var(--muted)]">Банкротство:</div><ul className="mt-0.5 list-disc space-y-0.5 pl-4">{report.facts.bankruptcy.map((item, index) => <li key={index}>{item.title ?? "Сведения о банкротстве"}{item.description ? ` — ${item.description}` : ""} {renderSources(item.sourceIds)}</li>)}</ul></div>}
        {report.facts.unreliableInfo.length > 0 && <div className="mt-2"><div className="text-[var(--muted)]">Недостоверные сведения:</div><ul className="mt-0.5 list-disc space-y-0.5 pl-4">{report.facts.unreliableInfo.map((item, index) => <li key={index}>{item.title ?? "Недостоверные сведения"}{item.description ? ` — ${item.description}` : ""} {renderSources(item.sourceIds)}</li>)}</ul></div>}
        {report.facts.contradictions.length > 0 && <div className="mt-2 rounded border border-[var(--warning)] p-1.5"><div className="font-medium text-[var(--warning)]">Противоречия</div><ul className="mt-0.5 list-disc pl-4">{report.facts.contradictions.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
        {report.facts.missing.length > 0 && <div className="mt-2"><div className="text-[var(--muted)]">Отсутствующие данные:</div><ul className="mt-0.5 list-disc space-y-0.5 pl-4">{report.facts.missing.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
        <p className="mt-2 text-[10px] text-[var(--muted)]">Отсутствие найденных сведений не означает отсутствие риска. Отчёт не является гарантией платёжеспособности или юридическим заключением.</p>
      </section>

      <section className="rounded border border-[var(--border)] p-2" aria-label="Коммерческий потенциал">
        <h3 className="mb-1.5 font-medium">Коммерческий анализ и рекомендации</h3>
        {report.commercial.description && <p className="mb-1.5">{report.commercial.description}</p>}
        {(report.commercial.confirmedFacts?.length ?? 0) > 0 && <div className="mb-2"><div className="text-[var(--muted)]">Подтверждённые сведения:</div><ul className="mt-0.5 list-disc space-y-0.5 pl-4">{report.commercial.confirmedFacts!.map((item, index) => <li key={index}>{item.text}</li>)}</ul></div>}
        <div className="mb-2 rounded border border-[var(--border)] p-1.5">
          <div className="mb-1 font-medium">Гипотезы (не подтверждённые факты)</div>
          <p className="mb-1 text-[10px] text-[var(--muted)]">Коммерческие выводы не подтверждают парк оборудования, потребности, финансовые показатели или кредитоспособность.</p>
          <ul className="list-disc space-y-0.5 pl-4">
            {[...(report.commercial.equipmentNeeds ?? []).map(item => ({ text: item.text, basis: item.basis })), ...(report.commercial.hypotheses ?? []).map(item => ({ text: item.text, basis: item.basis }))].filter(item => item.text).slice(0, 12).map((item, index) => <li key={index}>{item.text}{item.basis ? <span className="text-[var(--muted)]"> — основание: {item.basis}</span> : null}</li>)}
          </ul>
        </div>
        {(report.commercial.cooperationDirections?.length ?? 0) > 0 && <div className="mb-2"><div className="text-[var(--muted)]">Возможные направления сотрудничества:</div><ul className="mt-0.5 list-disc space-y-0.5 pl-4">{report.commercial.cooperationDirections!.map((item, index) => <li key={index}>{item.text}</li>)}</ul></div>}
        {(report.commercial.recommendations?.length ?? 0) > 0 && <div><div className="text-[var(--muted)]">Рекомендации менеджеру:</div><ul className="mt-0.5 list-disc space-y-0.5 pl-4">{report.commercial.recommendations!.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
      </section>

      <section className="rounded border border-[var(--border)] p-2" aria-label="Источники отчёта">
        <h3 className="mb-1.5 font-medium">Источники и даты получения</h3>
        {(report.sources?.length ?? 0) === 0 && <p className="text-[var(--muted)]">Подтверждённых внешних источников нет; использована локальная карточка организации.</p>}
        <ul className="space-y-1">{report.sources.map(source => <li key={source.id} className="flex flex-wrap items-start gap-2 rounded border border-[var(--border)] p-1.5">
          <span className="shrink-0 rounded bg-[var(--selected)] px-1 text-[10px]">{source.id}</span>
          <div className="min-w-0 flex-1">
            {source.citationConfirmed && source.url ? <a href={source.url} target="_blank" rel="noopener noreferrer" className="break-words underline">{source.title || source.url}</a> : <span className="break-words">{source.title}</span>}
            {source.excerpt ? <span className="block text-[10px] text-[var(--muted)]">{source.excerpt}</span> : null}
            <span className="block text-[10px] text-[var(--muted)]">{source.kind === "dadata_cache" ? "DaData (кэш)" : source.kind === "web_search" ? "Веб-поиск" : source.kind} · получено {fmtDate(source.fetchedAt)}{source.stale ? " · устарело" : ""}{source.citationConfirmed ? " · ссылка подтверждена" : " · ссылка не подтверждена"}</span>
          </div>
        </li>)}</ul>
      </section>

      {data.history.length > 0 && <section className="rounded border border-[var(--border)] p-2" aria-label="История проверок">
        <h3 className="mb-1.5 font-medium">История проверок ({data.history.length})</h3>
        <div className="flex flex-wrap gap-1">{data.history.map(item => <button key={item.reportId} type="button" onClick={() => void load(item.reportId)} className={`rounded border px-2 py-1 text-left text-[10px] ${report.reportId === item.reportId ? "border-[var(--accent)] bg-[var(--selected)]" : "border-[var(--border)] hover:bg-[var(--hover)]"}`} title="Открыть сохранённый отчёт без интернета">{fmtDate(item.checkedAt)} · {STATUS_LABEL[item.status] ?? item.status}{item.webSearchUsed ? " · веб" : ""}</button>)}</div>
        <p className="mt-1 text-[10px] text-[var(--muted)]">Сохранённые отчёты доступны без интернета; выберите дату, чтобы открыть нужную проверку.</p>
      </section>}

      <p className="text-[10px] text-[var(--muted)]">{report.disclaimer}</p>
    </>}
  </div>;
}
