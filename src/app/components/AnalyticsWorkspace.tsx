"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { createLatestRequestGuard } from "../customerProfileRequests";
import EquipmentPanel from "./EquipmentPanel";

type Account = { host: string; port: number; login: string };
type AnalyticsFilter = { dateFrom: string; dateTo: string; accountKey: string; managerId: string; organizationId: string; documentType: string; currency: string };
type ManagerRow = { managerId: number | null; managerName: string; invoiceCount: number; invoiceTotalsByCurrency: Record<string, number>; commercialOffers: number; requests: number; organizationsCount: number };
type OrgRow = { organizationId: number | null; organizationName: string | null; inn: string | null; invoiceCount: number; invoiceTotalsByCurrency: Record<string, number>; commercialOffers: number; requests: number; contracts: number; specifications: number; lastActivityDate: string | null; managers: string[] };
type Bucket = { start: number; end: number; label: string; invoiceCount: number; invoiceFacturaUpd: number; invoiceTotalsByCurrency: Record<string, { count: number; totalMinor: number; averageMinor: number }>; commercialOffers: number; requests: number; contracts: number; specifications: number };
type Fact = { reference?: string; documentType?: string; number?: string; invoiceDate?: string; invoiceId?: number; requestId?: number; customerName?: string; currency?: string; totalMinor?: number; organizationId?: number | null; organizationName?: string | null; managerName?: string | null; dateUtc?: number; [key: string]: unknown };
type AnalyticsData = {
  filter: Record<string, unknown>;
  resolvedPeriod: { from: string | null; to: string | null };
  metrics: { issuedInvoices: { count: number; totalsByCurrency: Record<string, { count: number; totalMinor: number; averageMinor: number }>; isRevenue: boolean }; invoiceFacturaUpd: { count: number; totalsByCurrency: Record<string, { count: number; totalMinor: number }> }; commercialOffers: number; requests: number; contracts: number; specifications: number; organizationsCount: number; newOrganizationsCount?: number | null };
  comparison?: { issuedInvoices?: { current: number; previous: number; delta: number; percent: number | null }; commercialOffers?: { current: number; previous: number; delta: number; percent: number | null }; requests?: { current: number; previous: number; delta: number; percent: number | null }; organizations?: { current: number; previous: number; delta: number; percent: number | null }; issuedInvoiceTotalsByCurrency?: Record<string, { currentMinor: number; previousMinor: number; deltaMinor: number; percent: number | null }> } | null;
  previousPeriod?: { from: string; to: string } | null;
  dynamics: Bucket[];
  dynamicsGranularity?: string;
  byManager: ManagerRow[];
  topOrganizations: OrgRow[];
  facts: Fact[];
  factsTotal: number;
  unlinkedFacts: number;
  quality: { includedFacts: number; excludedFacts: number; undatedFacts: number; reviewQueueCount: number; reviewQueue: { kind: string; reference?: string; reasons?: string[]; number?: string; documentId?: number; filename?: string }[]; coverage: Record<string, unknown>; note: string };
  filterOptions: { accounts: string[]; managers: { id: number; name: string; active: boolean }[]; organizations: { id: number; name: string | null; inn: string; managerId: number | null; managerName: string | null }[]; documentTypes: string[]; currencies: string[] };
};
type DrillFilter = { kind: "metric"; metric: "requests"|"proposals"|"accounting"|"unlinked"; label: string } | { kind: "clients"; label: string } | { kind: "bucket"; start: number; end: number; label: string } | { kind: "organization"; id: number | null; label: string } | { kind: "manager"; id: number | null; label: string } | { kind: "review"; label: string } | null;
type Drilldown = { reference: string; fact?: Record<string, unknown> | null; revisions?: Record<string, unknown>[]; items?: Record<string, unknown>[]; messages?: { login: string; header: unknown }[]; documents?: Record<string, unknown>[]; note?: string; revisionCount?: number };
type AiReport = { provider: string; model: string; cached: boolean; paidModelUsed: boolean; usage?: { promptTokens?: number; completionTokens?: number; totalTokens?: number }; report: { trends: string[]; concentration: string[]; activityChanges: string[]; growthPoints: string[]; facts: string[]; hypotheses: string[]; recommendations: string[] } };

const PERSONAL_MANAGERS="mine-and-common";
const EMPTY_FILTER: AnalyticsFilter = { dateFrom: "", dateTo: "", accountKey: "", managerId: PERSONAL_MANAGERS, organizationId: "", documentType: "", currency: "" };
const TYPE_LABELS: Record<string, string> = { payment_invoice: "Счёт на оплату", invoice_factura_upd: "Счёт-фактура/УПД", commercial_offer: "КП", request: "Заявка", contract: "Договор", specification: "Спецификация" };
const currency = (minor: number) => (minor / 100).toLocaleString("ru-RU", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const dateInput = (unix: number) => new Date(unix * 1000).toISOString().slice(0, 10);

function DeltaBadge({ value }: { value?: { delta: number; percent: number | null } }) {
  if (!value) return null;
  const positive = value.delta > 0;
  const negative = value.delta < 0;
  return <span className={`ml-1 text-[10px] ${positive ? "text-[var(--success)]" : negative ? "text-[var(--error)]" : "text-[var(--muted)]"}`}>{positive ? "▲" : negative ? "▼" : "•"} {value.delta > 0 ? "+" : ""}{value.delta}{value.percent !== null ? ` (${value.percent > 0 ? "+" : ""}${value.percent}%)` : ""}</span>;
}

function MetricsCard({ title, children, onClick }: { title: string; children: React.ReactNode; onClick:()=>void }) {
  return <button type="button" onClick={onClick} className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 text-left hover:bg-[var(--hover)]"><span className="block text-xs font-medium text-[var(--muted)]">{title}</span><div className="mt-1 text-[var(--text)]">{children}</div><span className="mt-2 block text-[11px] text-[var(--accent)]">Посмотреть список →</span></button>;
}

function DynamicsChart({ data, onSelect }: { data: Bucket[]; onSelect: (bucket: Bucket) => void }) {
  const max=Math.max(1,...data.flatMap(b=>[b.requests,b.invoiceCount+b.commercialOffers]));
  if(!data.some(b=>b.requests||b.invoiceCount||b.commercialOffers)) return <p className="py-5 text-xs text-[var(--muted)]">Нет распознанных входящих заявок и исходящих предложений за выбранный период.</p>;
  return <div>
    <div className="mb-2 flex gap-4 text-xs text-[var(--muted)]"><span><span className="mr-1 inline-block h-2 w-2 rounded-sm bg-[var(--accent)]"/>Входящие заявки</span><span><span className="mr-1 inline-block h-2 w-2 rounded-sm bg-[var(--success)]"/>Счета и КП</span></div>
    <div className="flex items-end gap-1 overflow-x-auto pb-2">{data.map(b=><button type="button" key={b.start} onClick={()=>onSelect(b)} title={`${b.label}: заявок ${b.requests}, счетов и КП ${b.invoiceCount+b.commercialOffers}`} aria-label={`${b.label}: заявки ${b.requests}, предложения ${b.invoiceCount+b.commercialOffers}`} className="flex min-w-9 flex-1 flex-col items-center rounded px-1 hover:bg-[var(--hover)]"><span className="flex h-24 items-end gap-1"><span className="w-2 rounded-t bg-[var(--accent)]" style={{height:`${b.requests/max*100}%`}}/><span className="w-2 rounded-t bg-[var(--success)]" style={{height:`${(b.invoiceCount+b.commercialOffers)/max*100}%`}}/></span><span className="mt-1 text-[10px] text-[var(--muted)]">{b.label.slice(5)}</span></button>)}</div>
  </div>;
}

export default function AnalyticsWorkspace({ accounts, onOpenMail }: { accounts: Account[]; onOpenMail: (login: string, header: unknown) => void }) {
  const [tab, setTab] = useState<"analytics" | "equipment">("analytics");
  const [filter, setFilter] = useState<AnalyticsFilter>(EMPTY_FILTER);
  const [ready, setReady] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [data, setData] = useState<AnalyticsData | null>(null);
  const [drillFilter, setDrillFilter] = useState<DrillFilter>(null);
  const [drilldown, setDrilldown] = useState<{ loading: boolean; error: string; data: Drilldown | null } | null>(null);
  const [aiLoading, setAiLoading] = useState(false);
  const [aiError, setAiError] = useState("");
  const [aiReport, setAiReport] = useState<AiReport | null>(null);
  const [aiNotice, setAiNotice] = useState("");
  const listGuard = useRef(createLatestRequestGuard());
  const detailGuard = useRef(createLatestRequestGuard());
  const aiGuard = useRef(createLatestRequestGuard());
  const aiPending = useRef(false);

  useEffect(() => { let active = true; void invoke<string | null>("load_setting", { key: "analytics-filters" }).then(raw => { if (!active) return; if (raw) { try { const parsed = JSON.parse(raw); if (parsed && typeof parsed === "object") { const saved=Object.fromEntries(Object.entries(parsed).filter(([k]) => k in EMPTY_FILTER).map(([k, v]) => [k, typeof v === "string" ? v : ""])); if(parsed.version!==2&&!saved.managerId)saved.managerId=PERSONAL_MANAGERS;setFilter({...EMPTY_FILTER,...saved}); } } catch {} } setReady(true); }).catch(() => { if (active) setReady(true); }); return () => { active = false; }; }, []);

  const payload = useMemo(() => ({ dateFrom: filter.dateFrom || null, dateTo: filter.dateTo || null, accountKey: filter.accountKey || null, managerId: filter.managerId&&filter.managerId!==PERSONAL_MANAGERS ? Number(filter.managerId) : null, managerNames:filter.managerId===PERSONAL_MANAGERS?["Шевченко","Общие"]:null, organizationId: filter.organizationId ? Number(filter.organizationId) : null, documentType: filter.documentType || null, currency: filter.currency || null }), [filter]);

  useEffect(() => { if (!ready) return; void invoke("save_setting", { key: "analytics-filters", payload: JSON.stringify({...filter,version:2}) }).catch(() => {}); }, [filter, ready]);

  const load = useCallback(async () => {
    const request = listGuard.current.begin();
    setLoading(true); setError("");
    try {
      const next = await invoke<AnalyticsData>("commercial_analytics", { filter: payload });
      if (listGuard.current.isCurrent(request)) setData(next);
    }
    catch (cause) { if (listGuard.current.isCurrent(request)) setError(String(cause)); }
    finally { if (listGuard.current.isCurrent(request)) setLoading(false); }
  }, [payload]);

  useEffect(() => {
    setAiReport(null); setAiNotice(""); setAiError("");
    setDrilldown(null); setDrillFilter(null);
    if (ready) void load();
    return () => { listGuard.current.cancel(); detailGuard.current.cancel(); aiGuard.current.cancel(); };
  }, [ready, load]);

  const closeDrilldown = () => { detailGuard.current.cancel(); setDrilldown(null); };

  const openDrilldown = async (reference: string) => {
    const request = detailGuard.current.begin();
    setDrilldown({ loading: true, error: "", data: null });
    try {
      const next = await invoke<Drilldown>("commercial_analytics_drilldown", { reference });
      if (detailGuard.current.isCurrent(request)) setDrilldown({ loading: false, error: "", data: next });
    }
    catch (cause) { if (detailGuard.current.isCurrent(request)) setDrilldown({ loading: false, error: String(cause), data: null }); }
  };

  const generateReport = async () => {
    if (aiPending.current || loading) return;
    aiPending.current = true;
    const request = aiGuard.current.begin();
    setAiLoading(true); setAiError(""); setAiNotice("");
    try {
      const result = await invoke<{ report: AiReport }>("commercial_ai_report", { filter: payload, force: false });
      if (!aiGuard.current.isCurrent(request)) return;
      const report = result.report;
      setAiReport(report);
      setAiNotice(`Отчёт сформирован: ${report.provider} · ${report.model}${report.cached ? " · из кеша" : ""}${report.paidModelUsed ? " · аналитическая модель" : ""}. Переданы только агрегаты; проверьте выводы.`);
    } catch (cause) { if (aiGuard.current.isCurrent(request)) setAiError(String(cause)); }
    finally { aiPending.current = false; setAiLoading(false); }
  };

  const visibleFacts = useMemo(() => {
    if (!data || !drillFilter) return [];
    return data.facts.filter(fact => {
      if (drillFilter.kind === "bucket") { const t = fact.dateUtc ?? 0; return t >= drillFilter.start && t <= drillFilter.end; }
      if (drillFilter.kind === "organization") return (fact.organizationId ?? null) === drillFilter.id;
      if (drillFilter.kind === "manager") return (fact.managerId ?? null) === drillFilter.id;
      if(drillFilter.kind==="metric") {switch(drillFilter.metric){case "requests":return fact.documentType==="request";case "proposals":return fact.documentType==="payment_invoice"||fact.documentType==="commercial_offer";case "accounting":return fact.documentType==="invoice_factura_upd";case "unlinked":return fact.organizationId==null;}}
      return false;
    });
  }, [data, drillFilter]);

  const metrics = data?.metrics;
  const invoiceCurrencies = Object.entries(metrics?.issuedInvoices.totalsByCurrency ?? {});

  return <section className="flex h-full min-h-0 flex-col bg-[var(--background)] text-[var(--text)]" aria-label="Коммерческая аналитика">
    <nav aria-label="Разделы аналитики" className="flex shrink-0 gap-1 border-b border-[var(--border)] bg-[var(--surface)] px-3 py-1.5">
      {([["analytics", "Коммерческая аналитика"], ["equipment", "Оборудование и цены"]] as const).map(([key,label]) => <button key={key} type="button" aria-pressed={tab===key} onClick={()=>{closeDrilldown();setTab(key);}} className={`rounded px-3 py-1.5 text-xs ${tab===key?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}>{label}</button>)}
    </nav>
    {tab==="equipment" ? <EquipmentPanel organizations={data?.filterOptions.organizations??[]} onOpenSource={reference=>void openDrilldown(reference)}/> : <>
    <header className="shrink-0 border-b border-[var(--border)] bg-[var(--surface)] p-3">
      <div className="flex flex-wrap items-center gap-2">
        <h1 className="mr-2 text-base font-semibold">Аналитика</h1>
        <label className="text-xs">Период с<input type="date" aria-label="Период с" className="ml-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.dateFrom} onChange={e => setFilter(old => ({ ...old, dateFrom: e.target.value }))} /></label>
        <label className="text-xs">по<input type="date" aria-label="Период по" className="ml-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.dateTo} onChange={e => setFilter(old => ({ ...old, dateTo: e.target.value }))} /></label>
        <select aria-label="Аккаунт" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.accountKey} onChange={e => setFilter(old => ({ ...old, accountKey: e.target.value }))}><option value="">Все аккаунты</option>{accounts.map(account => { const key = JSON.stringify([account.host, account.port, account.login]); return <option key={key} value={key}>{account.login}</option>; })}</select>
        <select aria-label="Менеджер" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.managerId} onChange={e => setFilter(old => ({ ...old, managerId: e.target.value }))}><option value={PERSONAL_MANAGERS}>Шевченко и Общие</option><option value="">Все менеджеры</option>{(data?.filterOptions.managers ?? []).map(manager => <option key={manager.id} value={manager.id}>{manager.name}</option>)}</select>
        <select aria-label="Организация" className="max-w-52 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.organizationId} onChange={e => setFilter(old => ({ ...old, organizationId: e.target.value }))}><option value="">Все организации</option>{(data?.filterOptions.organizations ?? []).map(org => <option key={org.id} value={org.id}>{org.name ?? "ИНН " + org.inn}</option>)}</select>
        <select aria-label="Тип документа" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.documentType} onChange={e => setFilter(old => ({ ...old, documentType: e.target.value }))}><option value="">Все типы</option><option value="proposal">Счета и КП вместе</option>{Object.entries(TYPE_LABELS).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select>
        <select aria-label="Валюта" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.currency} onChange={e => setFilter(old => ({ ...old, currency: e.target.value }))}><option value="">Все валюты</option>{Array.from(new Set([...(data?.filterOptions.currencies ?? []), "RUB", "USD", "EUR"])).map(code => <option key={code} value={code}>{code}</option>)}</select>
        <button type="button" onClick={() => { setFilter(EMPTY_FILTER); setDrillFilter(null); }} className="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)]">Сбросить</button>
        <button type="button" disabled={loading} onClick={() => void load()} className="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)] disabled:opacity-50">{loading ? "Загрузка…" : "Обновить"}</button>
        <button type="button" disabled={aiLoading || loading || !data} onClick={() => void generateReport()} className="ml-auto rounded bg-[var(--accent)] px-3 py-1 text-xs text-[var(--on-accent)] disabled:opacity-50">{aiLoading ? "AI-отчёт…" : "AI-отчёт по выборке"}</button>
      </div>
      {data && <p className="mt-1 text-[10px] text-[var(--muted)]">Период: {data.resolvedPeriod.from ?? "всё время"}{data.resolvedPeriod.to ? ` — ${data.resolvedPeriod.to}` : ""} · Суммы счетов не являются выручкой · валюты не смешиваются · версии и копии не суммируются.</p>}
      {error && <p role="alert" className="mt-2 text-xs text-[var(--error)]">{error}</p>}
    </header>
    <div className="min-h-0 flex-1 overflow-y-auto p-3">
      {!data && !loading && !error && <p className="text-sm text-[var(--muted)]">Нет данных аналитики.</p>}
      {data && <div className="space-y-3">
        <div className="grid grid-cols-2 gap-2 lg:grid-cols-4">
          <MetricsCard title="Входящие заявки" onClick={()=>setDrillFilter({kind:"metric",metric:"requests",label:"Входящие заявки"})}><span className="text-2xl font-semibold">{metrics?.requests??0}</span><DeltaBadge value={data.comparison?.requests}/><p className="mt-1 text-[11px] text-[var(--muted)]">Распознанные документы-заявки от клиентов</p></MetricsCard>
          <MetricsCard title="Отправленные счета и КП" onClick={()=>setDrillFilter({kind:"metric",metric:"proposals",label:"Отправленные счета и КП"})}><span className="text-2xl font-semibold">{(metrics?.issuedInvoices.count??0)+(metrics?.commercialOffers??0)}</span><p className="mt-1 text-[11px] text-[var(--muted)]">Документы, не уникальные сделки</p>{invoiceCurrencies.map(([code,total])=><p key={code} className="text-[11px] text-[var(--muted)]">Сумма счетов: {currency(total.totalMinor)} {code}</p>)}</MetricsCard>
          <MetricsCard title="Клиенты с документами" onClick={()=>setDrillFilter({kind:"clients",label:"Клиенты с документами"})}><span className="text-2xl font-semibold">{metrics?.organizationsCount??0}</span><p className="mt-1 text-[11px] text-[var(--muted)]">Уникальные карточки CRM в выбранном периоде</p></MetricsCard>
          <MetricsCard title="Документы без привязки к клиенту" onClick={()=>setDrillFilter({kind:"metric",metric:"unlinked",label:"Документы без организации"})}><span className="text-2xl font-semibold">{data.unlinkedFacts??0}</span><p className="mt-1 text-[11px] text-[var(--muted)]">Не учитываются в количестве клиентов</p></MetricsCard>
        </div>

        {drillFilter?.kind==="clients"&&<section className="rounded-lg border border-[var(--border)] p-3"><div className="mb-2 flex justify-between text-sm font-medium">Клиенты ({data.topOrganizations.length})<button onClick={()=>setDrillFilter(null)} className="text-xs text-[var(--muted)]">Закрыть</button></div><div className="max-h-64 overflow-y-auto">{data.topOrganizations.map(org=><button key={org.organizationId} onClick={()=>setDrillFilter({kind:"organization",id:org.organizationId,label:org.organizationName??"Клиент"})} className="flex w-full items-center justify-between gap-2 border-b border-[var(--border)] p-2 text-left text-xs hover:bg-[var(--hover)]"><span>{org.organizationName??"Клиент"} · ИНН {org.inn}</span><span className="shrink-0">Заявок: {org.requests} · Счетов и КП: {org.invoiceCount+org.commercialOffers}</span></button>)}</div></section>}
        {drillFilter && drillFilter.kind !== "review" && drillFilter.kind !== "clients" && <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="Исходные данные">
          <div className="mb-2 flex items-center justify-between gap-2"><h2 className="text-sm font-medium">Исходные данные · {drillFilter.label}</h2><button type="button" onClick={() => setDrillFilter(null)} className="rounded px-2 py-0.5 text-[var(--muted)] hover:bg-[var(--hover)]">Закрыть</button></div>
          {data.factsTotal>data.facts.length&&<p className="mb-2 text-xs text-[var(--muted)]">Показаны данные из последних {data.facts.length} документов. Уточните период, чтобы увидеть остальные.</p>}<div className="max-h-64 space-y-1 overflow-y-auto">{visibleFacts.map((fact, index) => <button key={fact.reference ?? index} type="button" onClick={() => fact.reference && void openDrilldown(fact.reference)} className="flex w-full items-center gap-2 rounded border border-[var(--border)] p-2 text-left text-xs hover:bg-[var(--hover)]"><span className="min-w-0 flex-1"><span className="block truncate font-medium">{TYPE_LABELS[fact.documentType ?? ""] ?? fact.documentType ?? "Документ"}{(fact.number??fact.externalNumber) ? ` №${String(fact.number??fact.externalNumber)}` : ""} · {fact.organizationName ?? "организация не определена"}</span><span className="block truncate text-[10px] text-[var(--muted)]">{fact.invoiceDate ?? (fact.dateUtc ? dateInput(fact.dateUtc) : "")}{fact.managerName ? ` · ${fact.managerName}` : ""}</span></span>{fact.totalMinor != null && <span className="shrink-0">{fact.currency} {currency(fact.totalMinor)}</span>}</button>)}{!visibleFacts.length && <p className="text-xs text-[var(--muted)]">Нет фактов в выбранном срезе.</p>}</div>
        </section>}

        {data.comparison && data.previousPeriod && <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 text-xs"><div className="mb-1 font-medium">Сравнение с предыдущим периодом ({data.previousPeriod.from} — {data.previousPeriod.to})</div><div className="flex flex-wrap gap-x-4 gap-y-1 text-[11px] text-[var(--muted)]">{Object.entries(data.comparison.issuedInvoiceTotalsByCurrency ?? {}).map(([code, item]) => <span key={code}>{code}: {currency(item.currentMinor)} / {currency(item.previousMinor)} <DeltaBadge value={{ delta: item.deltaMinor, percent: item.percent }} /></span>)}</div></div>}

        <div className="grid grid-cols-1 gap-3 xl:grid-cols-3">
          <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 xl:col-span-2" aria-label="Динамика по периодам">
            <div className="mb-1 flex items-center justify-between gap-2"><h2 className="text-sm font-medium">Динамика по периодам</h2><span className="text-[10px] text-[var(--muted)]">{data.dynamicsGranularity === "day" ? "дни" : data.dynamicsGranularity === "week" ? "недели" : "месяцы"}</span></div>
            <DynamicsChart data={data.dynamics} onSelect={bucket => setDrillFilter({ kind: "bucket", start: bucket.start, end: bucket.end, label: bucket.label })} />
          </section>
          <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="Качество данных">
            <h2 className="mb-1 text-sm font-medium">Полнота данных</h2><p className="mb-2 text-xs text-[var(--muted)]">Учитываются только распознанные документы. Ноль не означает отсутствие продаж или писем.</p>
            <div className="space-y-1 text-xs">
              <p>Учтено документов: {data.quality.includedFacts} · исключено: {data.quality.excludedFacts}</p>
              <p>Требуют проверки: {data.quality.reviewQueueCount}</p>
              <details><summary className="cursor-pointer text-[var(--muted)]">Техническая статистика</summary>{(() => {
                const cov = data.quality.coverage as { invoices?: { canonicalFacts?: number; includedFacts?: number; revisions?: number; sources?: number }; salesFacts?: { canonicalFacts?: number; includedFacts?: number }; crmVerifiedMailLinks?: number; missing?: { documentsWithoutClassification?: number; classifiedUnknown?: number; rejectedClassifications?: number } } | undefined;
                if (!cov) return null;
                return <p className="text-[11px] text-[var(--muted)]">Покрытие базы: счета {cov.invoices?.includedFacts ?? 0}/{cov.invoices?.canonicalFacts ?? 0} (версий: {cov.invoices?.revisions ?? 0}, источников: {cov.invoices?.sources ?? 0}); коммерческие документы {cov.salesFacts?.includedFacts ?? 0}/{cov.salesFacts?.canonicalFacts ?? 0}; проверенных связей CRM с письмами: {cov.crmVerifiedMailLinks ?? 0}; без классификации документов: {cov.missing?.documentsWithoutClassification ?? 0}; unknown: {cov.missing?.classifiedUnknown ?? 0}; отклонено: {cov.missing?.rejectedClassifications ?? 0}.</p>;
              })()}</details>
              <p className="text-[11px] text-[var(--muted)]">{data.quality.note}</p>
              <button type="button" onClick={() => setDrillFilter({ kind: "review", label: "Очередь проверки" })} className="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)]">Показать очередь проверки</button>
              {drillFilter?.kind === "review" && <div className="max-h-48 space-y-1 overflow-y-auto pt-1">{data.quality.reviewQueue.map((item, index) => <button key={index} type="button" onClick={() => item.reference && void openDrilldown(item.reference)} disabled={!item.reference} className="block w-full rounded border border-[var(--border)] p-1.5 text-left text-[11px] hover:bg-[var(--hover)] disabled:opacity-60"><span className="font-medium">{item.kind}</span>{item.number ? ` №${item.number}` : ""}{item.filename ? ` · ${item.filename}` : ""}<span className="block text-[var(--muted)]">{(item.reasons ?? []).join(", ")}</span></button>)}</div>}
            </div>
          </section>
        </div>

        <div className="grid grid-cols-1 gap-3 xl:grid-cols-2">
          <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="Клиенты с документами">
            <h2 className="mb-2 text-sm font-medium">Клиенты с документами</h2>
            <div className="space-y-1 max-h-72 overflow-y-auto">{data.topOrganizations.map(org => <button key={org.organizationId ?? org.organizationName ?? "none"} type="button" onClick={() => setDrillFilter({ kind: "organization", id: org.organizationId ?? null, label: org.organizationName ?? "Без организации" })} className="flex w-full items-center gap-2 rounded border border-[var(--border)] p-2 text-left text-xs hover:bg-[var(--hover)]"><span className="min-w-0 flex-1"><span className="block truncate font-medium">{org.organizationName ?? "Организация не определена"}</span><span className="block truncate text-[10px] text-[var(--muted)]">{org.inn ? `ИНН ${org.inn} · ` : ""}Заявок: {org.requests}{org.managers.length ? ` · ${org.managers.join(", ")}` : ""}</span></span><span className="shrink-0 text-right"><span className="block font-medium">Счета и КП: {org.invoiceCount+org.commercialOffers}</span>{Object.entries(org.invoiceTotalsByCurrency).map(([code, total]) => <span key={code} className="block text-[10px] text-[var(--muted)]">{code}: {currency(total)}</span>)}</span></button>)}{!data.topOrganizations.length && <p className="text-xs text-[var(--muted)]">Нет организаций в выборке.</p>}</div>
          </section>
          <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="Распределение по менеджерам">
            <h2 className="mb-2 text-sm font-medium">По менеджерам</h2>
            <div className="space-y-1 max-h-72 overflow-y-auto">{data.byManager.map(manager => { const max = Math.max(1, ...data.byManager.map(item => item.invoiceCount+item.commercialOffers+item.requests)); return <button key={manager.managerId ?? "none"} type="button" onClick={() => setDrillFilter({ kind: "manager", id: manager.managerId, label: manager.managerName })} className="block w-full rounded border border-[var(--border)] p-2 text-left text-xs hover:bg-[var(--hover)]"><div className="flex items-center justify-between gap-2"><span className="truncate font-medium">{manager.managerName}</span><span>заявок: {manager.requests} · счетов и КП: {manager.invoiceCount+manager.commercialOffers}</span></div><div className="mt-1 h-1.5 rounded bg-[var(--list)]"><div className="h-1.5 rounded bg-[var(--accent)]" style={{ width: `${Math.round((manager.invoiceCount+manager.commercialOffers+manager.requests) / max * 100)}%` }} /></div>{Object.entries(manager.invoiceTotalsByCurrency).map(([code, total]) => <span key={code} className="mt-0.5 inline-block pr-2 text-[10px] text-[var(--muted)]">{code}: {currency(total)}</span>)}</button>; })}{!data.byManager.length && <p className="text-xs text-[var(--muted)]">Нет данных по менеджерам.</p>}</div>
          </section>
        </div>

        {(aiNotice || aiError || aiReport) && <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="AI-отчёт">
          <div className="mb-1 flex items-center justify-between gap-2"><h2 className="text-sm font-medium">AI-отчёт по агрегатам</h2><button type="button" onClick={() => { setAiReport(null); setAiNotice(""); setAiError(""); }} className="rounded px-2 py-0.5 text-[var(--muted)] hover:bg-[var(--hover)]">Закрыть</button></div>
          {aiError && <p role="alert" className="text-xs text-[var(--error)]">{aiError}</p>}
          {aiNotice && <p className="mb-2 text-[11px] text-[var(--muted)]">{aiNotice}</p>}
          {aiReport && <div className="grid grid-cols-1 gap-2 text-xs md:grid-cols-3">
            {([["facts", "Факты"], ["hypotheses", "Гипотезы"], ["recommendations", "Рекомендации"], ["trends", "Тенденции"], ["concentration", "Концентрация клиентов"], ["activityChanges", "Изменения активности"], ["growthPoints", "Точки роста"]] as const).map(([key, label]) => <div key={key} className="rounded border border-[var(--border)] p-2"><div className="mb-1 font-medium">{label}</div>{(aiReport.report[key] ?? []).length ? <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-[var(--text-secondary)]">{(aiReport.report[key] ?? []).map((line, index) => <li key={index}>{line}</li>)}</ul> : <p className="text-[11px] text-[var(--muted)]">—</p>}</div>)}
          </div>}
        </section>}
      </div>}
    </div>

    </>}
    {drilldown && <div className="fixed inset-0 z-[85] flex items-center justify-center bg-black/30 p-4" role="dialog" aria-modal="true" aria-label="Детализация коммерческого факта">
      <section className="flex max-h-[85vh] w-[min(680px,95vw)] flex-col rounded-lg border border-[var(--border)] bg-[var(--surface)] text-xs shadow-[var(--elevation)]">
        <header className="flex items-center justify-between gap-2 border-b border-[var(--border)] p-3"><h2 className="min-w-0 truncate text-sm font-semibold">Детализация · {drilldown.data?.reference ?? "загрузка"}</h2><button type="button" onClick={closeDrilldown} className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]">Закрыть</button></header>
        <div className="min-h-0 flex-1 overflow-y-auto p-3">
          {drilldown.loading && <p className="text-[var(--muted)]">Загрузка…</p>}
          {drilldown.error && <p role="alert" className="text-[var(--error)]">{drilldown.error}</p>}
          {drilldown.data && <div className="space-y-3">
            {drilldown.data.note && <p className="text-[11px] text-[var(--muted)]">{drilldown.data.note}</p>}
            {drilldown.data.fact && <div className="rounded border border-[var(--border)] p-2"><div className="mb-1 font-medium">Факт · provenance</div><pre className="max-h-48 overflow-auto whitespace-pre-wrap break-words text-[11px] text-[var(--text-secondary)]">{JSON.stringify(drilldown.data.fact, null, 2)}</pre></div>}
            {(drilldown.data.items?.length ?? 0) > 0 && <div><div className="mb-1 font-medium">Позиции ({drilldown.data.items!.length})</div>{drilldown.data.items!.map((item, index) => <div key={index} className="mb-1 rounded border border-[var(--border)] p-2 text-[11px]"><span className="font-medium">{String(item.name ?? item.rawDescription ?? "")}</span>{item.quantity != null && <span> · {String(item.quantity)} {String(item.unit ?? "")}</span>}{item.totalMinor != null && <span> · {String(item.totalMinor)} minor</span>}</div>)}</div>}
            {(drilldown.data.revisions?.length ?? 0) > 0 && <div><div className="mb-1 font-medium">Версии ({drilldown.data.revisions!.length})</div>{drilldown.data.revisions!.map((revision, index) => <div key={index} className="mb-1 rounded border border-[var(--border)] p-2 text-[11px]">{String(revision.invoiceDate ?? "")} · {String(revision.currency ?? "")} · {String(revision.totalMinor ?? "")} minor{revision.revisionId ? ` · revision ${String(revision.revisionId)}` : ""}</div>)}</div>}
            {(drilldown.data.documents?.length ?? 0) > 0 && <div><div className="mb-1 font-medium">Исходные документы ({drilldown.data.documents!.length})</div>{drilldown.data.documents!.map((doc, index) => <div key={index} className="mb-1 rounded border border-[var(--border)] p-2 text-[11px]"><span className="font-medium">{String(doc.filename ?? "Документ")}</span><span className="ml-2 text-[var(--muted)]">{String(doc.mimeType ?? "")}{doc.documentId != null ? ` · document ${String(doc.documentId)}` : ""}</span></div>)}</div>}
            {(drilldown.data.messages?.length ?? 0) > 0 && <div><div className="mb-1 font-medium">Исходные письма ({drilldown.data.messages!.length})</div>{drilldown.data.messages!.map((message, index) => <button key={index} type="button" onClick={() => { onOpenMail(message.login, message.header); closeDrilldown(); }} className="mb-1 block w-full rounded border border-[var(--border)] p-2 text-left hover:bg-[var(--hover)]"><span className="font-medium">{String((message.header as Record<string, unknown>)?.subject ?? "Письмо")}</span><span className="ml-2 text-[var(--muted)]">{message.login}</span></button>)}</div>}
          </div>}
        </div>
      </section>
    </div>}
  </section>;
}
