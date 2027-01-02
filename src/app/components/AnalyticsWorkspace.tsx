"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { PERSONAL_MANAGERS, managerFilter } from "../workManagerScope";
import { ArrowLeft, ChevronRight, Eye, FileText, Mail, Users, SlidersHorizontal } from "lucide-react";
import { createLatestRequestGuard } from "../customerProfileRequests";
import EquipmentPanel from "./EquipmentPanel";
import SalesOpportunitiesPanel from "./SalesOpportunitiesPanel";
import PaymentImportPanel, { InvoicePaymentPanel, type InvoicePayment } from "./PaymentImportPanel";

type Account = { host: string; port: number; login: string };
type AnalyticsFilter = { dateFrom: string; dateTo: string; accountKey: string; managerId: string; organizationId: string; documentType: string; currency: string };
type ManagerRow = { managerId: number | null; managerName: string; invoiceCount: number; invoiceTotalsByCurrency: Record<string, number>; commercialOffers: number; requests: number; organizationsCount: number };
type OrgRow = { organizationId: number | null; organizationName: string | null; inn: string | null; invoiceCount: number; invoiceTotalsByCurrency: Record<string, number>; commercialOffers: number; requests: number; contracts: number; specifications: number; lastActivityDate: string | null; managers: string[] };
type Bucket = { start: number; end: number; label: string; invoiceCount: number; invoiceFacturaUpd: number; invoiceTotalsByCurrency: Record<string, { count: number; totalMinor: number; averageMinor: number }>; commercialOffers: number; requests: number; contracts: number; specifications: number };
type CommercialLink = { requestReference: string; proposalReference: string };
type Fact = { linkedProposals?: CommercialLink[]; linkedRequest?: CommercialLink; reference?: string; documentType?: string; number?: string; invoiceDate?: string; invoiceId?: number; requestId?: number; customerName?: string; currency?: string; totalMinor?: number; organizationId?: number | null; organizationName?: string | null; managerName?: string | null; dateUtc?: number; [key: string]: unknown };
type ReceiptDistribution = { id: number | null; name: string; totalsByCurrency: Record<string, number> };
type ReceiptAnalytics = { error?: string; count?: number; totalsByCurrency?: Record<string, number>; byManager?: ReceiptDistribution[]; byOrganization?: ReceiptDistribution[]; recentPayments?: { reference: string; number: string; date: string; documentNumber: string; currency: string; amountMinor: number; organizationName: string | null; managerName: string | null }[] };
type AnalyticsData = {
  receipts?: ReceiptAnalytics;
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
type DrillFilter = { kind: "managers"; label: string } | { kind: "report"; label: string } | { kind: "metric"; metric: "requests"|"proposals"|"accounting"|"unlinked"; label: string } | { kind: "clients"; label: string } | { kind: "bucket"; start: number; end: number; label: string } | { kind: "organization"; id: number | null; label: string } | { kind: "manager"; id: number | null; label: string } | { kind: "review"; label: string } | null;
type Drilldown = { payment?: InvoicePayment; reference: string; fact?: Record<string, unknown> | null; revisions?: Record<string, unknown>[]; items?: Record<string, unknown>[]; messages?: { login: string; header: unknown }[]; documents?: Record<string, unknown>[]; note?: string; revisionCount?: number };
type AiReport = { provider: string; model: string; cached: boolean; paidModelUsed: boolean; usage?: { promptTokens?: number; completionTokens?: number; totalTokens?: number }; report: { trends: string[]; concentration: string[]; activityChanges: string[]; growthPoints: string[]; facts: string[]; hypotheses: string[]; recommendations: string[] } };

const EMPTY_FILTER: AnalyticsFilter = { dateFrom: "", dateTo: "", accountKey: "", managerId: PERSONAL_MANAGERS, organizationId: "", documentType: "", currency: "" };
const TYPE_LABELS: Record<string, string> = { payment_invoice: "Счёт на оплату", invoice_factura_upd: "Счёт-фактура/УПД", commercial_offer: "КП", request: "Заявка", contract: "Договор", specification: "Спецификация" };
const REQUIREMENT_LABELS: Record<string,string> = {invoice:"Выставить счёт",price:"Сообщить цену / КП",availability:"Уточнить наличие",supply:"Подобрать или поставить товар",delivery_time:"Сообщить срок поставки",photo:"Отправить фотографию",passport:"Предоставить паспорт",certificate:"Предоставить сертификат"};
const currency = (minor: number) => (minor / 100).toLocaleString("ru-RU", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const dateInput = (unix: number) => new Date(unix * 1000).toISOString().slice(0, 10);

function reviewReason(reason:string):string {
  const labels:Record<string,string>={missing_number:"Не найден номер",missing_customer:"Не найден клиент",items_missing:"Не найдены позиции",missing_items:"Не найдены позиции",classification_unknown:"Не определён тип",missing_source:"Нет исходного письма",missing_mail_source:"Нет даты или источника письма",direction_not_confirmed:"Входящее направление не подтверждено",rejected_by_user:"Отклонено",missing_currency:"Не определена валюта",missing_date:"Не определена дата",direction_unknown:"Не определено направление",direction_incoming:"Входящий документ"};
  return labels[reason]??reason;
}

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

export type AnalyticsNavigationState={tab:"opportunities"|"analytics"|"equipment"|"payments";filter:AnalyticsFilter;path:NonNullable<DrillFilter>[];advanced:boolean};
export default function AnalyticsWorkspace({ accounts, onOpenMail, workManagerIds,navigationState,onNavigationState }: { navigationState?:AnalyticsNavigationState|null;onNavigationState?:(state:AnalyticsNavigationState)=>void;workManagerIds:number[]; accounts: Account[]; onOpenMail: (login: string, header: unknown) => void }) {
  const restored=useRef(navigationState).current;
  const navCallback=useRef(onNavigationState);navCallback.current=onNavigationState;
  const [tab, setTab] = useState<"opportunities" | "analytics" | "equipment" | "payments">(restored?.tab??"opportunities");
  const [filter, setFilter] = useState<AnalyticsFilter>(restored?.filter??EMPTY_FILTER);
  const [ready, setReady] = useState(!!restored);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [data, setData] = useState<AnalyticsData | null>(null);
  const [path, setPath] = useState<NonNullable<DrillFilter>[]>(()=>restored?.path.filter(v=>v.kind!=="report")??[]);
  const drillFilter=path[path.length-1]??null;
  const setDrillFilter=(next:DrillFilter)=>setPath(old=>next?[...old,next]:[]);
  const [detailTab,setDetailTab]=useState<"items"|"sources"|"history">("items");
  const [detailReference,setDetailReference]=useState("");
  const [previewError,setPreviewError]=useState("");
  const [previewBusy,setPreviewBusy]=useState(false);
  const [advanced,setAdvanced]=useState(restored?.advanced??false);
  const [drilldown, setDrilldown] = useState<{ loading: boolean; error: string; data: Drilldown | null } | null>(null);
  const [aiLoading, setAiLoading] = useState(false);
  const [aiError, setAiError] = useState("");
  const [aiReport, setAiReport] = useState<AiReport | null>(null);
  const [aiNotice, setAiNotice] = useState("");
  const listGuard = useRef(createLatestRequestGuard());
  const detailGuard = useRef(createLatestRequestGuard());
  const aiGuard = useRef(createLatestRequestGuard());
  const aiPending = useRef(false);

  useEffect(() => { if(restored)return;let active = true; void invoke<string | null>("load_setting", { key: "analytics-filters" }).then(raw => { if (!active) return; if (raw) { try { const parsed = JSON.parse(raw); if (parsed && typeof parsed === "object") { const saved=Object.fromEntries(Object.entries(parsed).filter(([k]) => k in EMPTY_FILTER).map(([k, v]) => [k, typeof v === "string" ? v : ""])); if(parsed.version!==2&&!saved.managerId)saved.managerId=PERSONAL_MANAGERS;setFilter({...EMPTY_FILTER,...saved}); } } catch {} } setReady(true); }).catch(() => { if (active) setReady(true); }); return () => { active = false; }; }, []);

  const payload = useMemo(() => ({ dateFrom: filter.dateFrom || null, dateTo: filter.dateTo || null, accountKey: filter.accountKey || null, ...managerFilter(filter.managerId,workManagerIds), organizationId: filter.organizationId ? Number(filter.organizationId) : null, documentType: filter.documentType || null, currency: filter.currency || null }), [filter,workManagerIds]);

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

  const viewScope=JSON.stringify([payload,tab]);
  const previousScope=useRef(viewScope);
  useEffect(()=>{if(ready)navCallback.current?.({tab,filter,path,advanced});},[ready,tab,filter,path,advanced]);
  useEffect(() => {
    setAiReport(null); setAiNotice(""); setAiError("");
    setDrilldown(null);if(previousScope.current!==viewScope){previousScope.current=viewScope;setPath([]);}
    if (ready && (tab==="analytics" || tab==="equipment")) void load();
    return () => { listGuard.current.cancel(); detailGuard.current.cancel(); aiGuard.current.cancel(); };
  }, [ready, load, tab,viewScope]);

  const closeDrilldown = () => { detailGuard.current.cancel(); setDrilldown(null); setPreviewError(""); };

  const openDrilldown = async (reference: string) => {
    const request = detailGuard.current.begin();
    setDetailReference(reference);setDetailTab("items");setPreviewError("");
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
    setDrillFilter({kind:"report",label:"AI-отчёт"});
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
      if (drillFilter.kind === "bucket") { const t = fact.dateUtc ?? 0; return t >= drillFilter.start && t <= drillFilter.end && ["request","payment_invoice","commercial_offer"].includes(fact.documentType??""); }
      if (drillFilter.kind === "organization") return (fact.organizationId ?? null) === drillFilter.id;
      if (drillFilter.kind === "manager") return (fact.managerId ?? null) === drillFilter.id;
      if(drillFilter.kind==="metric") {switch(drillFilter.metric){case "requests":return fact.documentType==="request";case "proposals":return fact.documentType==="payment_invoice"||fact.documentType==="commercial_offer";case "accounting":return fact.documentType==="invoice_factura_upd";case "unlinked":return fact.organizationId==null;}}
      return false;
    });
  }, [data, drillFilter]);

  const metrics = data?.metrics;
  const invoiceCurrencies = Object.entries(metrics?.issuedInvoices.totalsByCurrency ?? {});
  const detail=drilldown?.data;
  const record=detail?.fact;
  const selectedFact=data?.facts.find(f=>f.reference===detailReference);
  const detailKind=String(selectedFact?.documentType??record?.kind??record?.classificationKind??(detailReference.startsWith("invoice:")?"payment_invoice":""));
  const detailNumber=selectedFact?.number??selectedFact?.externalNumber??record?.number??record?.externalNumber;
  const requirements = Array.isArray(record?.requirements) ? record.requirements.flatMap((entry: unknown) => {const kind = typeof entry === "object" && entry !== null && "kind" in entry ? String(entry.kind) : ""; return REQUIREMENT_LABELS[kind] ? [REQUIREMENT_LABELS[kind]] : [];}) : [];
  const textRequest = detailKind === "request" && requirements.length > 0 && record?.documentId == null;
  const detailTitle=(textRequest?"Запрос из письма":TYPE_LABELS[detailKind]??"Документ")+(detailNumber?` №${String(detailNumber)}`:record?.filename?` · ${String(record.filename)}`:"");
  const detailCurrency=String(record?.currency??selectedFact?.currency??"");
  const goBack=()=>{if(drilldown)closeDrilldown();else setPath(old=>old.slice(0,-1));};
  const managerLabel=filter.managerId===PERSONAL_MANAGERS?"Моя рабочая область":filter.managerId?data?.filterOptions.managers.find(m=>String(m.id)===filter.managerId)?.name??"Выбранный менеджер":"Все менеджеры";
  const scopeLabel=[managerLabel,filter.accountKey?"Выбранный ящик":"",filter.organizationId?data?.filterOptions.organizations.find(o=>String(o.id)===filter.organizationId)?.name??"Выбранный клиент":"",filter.documentType?TYPE_LABELS[filter.documentType]??"Счета и КП":"",filter.currency].filter(Boolean).join(" · ");
  const previewOriginal=async(id:unknown)=>{if(typeof id!=="number"||previewBusy)return;setPreviewBusy(true);setPreviewError("");try{const ok=await invoke<boolean>("export_attachment",{id,preview:true});if(!ok)throw new Error("Не удалось открыть файл");}catch(cause){setPreviewError(String(cause));}finally{setPreviewBusy(false);}};

  return <section className="flex h-full min-h-0 flex-col bg-[var(--background)] text-[var(--text)]" aria-label="Развитие продаж">
    <nav aria-label="Разделы развития продаж" className="flex shrink-0 flex-wrap gap-1 border-b border-[var(--border)] bg-[var(--surface)] px-3 py-1.5">
      {([["opportunities", "Возможности"], ["analytics", "Аналитика"], ["equipment", "Оборудование"], ["payments", "Оплаты"]] as const).map(([key,label]) => <button key={key} type="button" aria-pressed={tab===key} onClick={()=>{closeDrilldown();setPath([]);setTab(key);}} className={`rounded px-3 py-1.5 text-xs ${tab===key?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}>{label}</button>)}
    </nav>
    {(path.length>0||drilldown)&&<div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border)] bg-[var(--surface)] px-3 py-2 text-xs"><button type="button" onClick={goBack} className="flex items-center gap-1 rounded px-2 py-1 hover:bg-[var(--hover)]"><ArrowLeft size={14}/>Назад</button><button type="button" className="text-[var(--accent)]" onClick={()=>{closeDrilldown();setPath([]);}}>{tab==="equipment"?"Оборудование и цены":"Сводка"}</button>{path.map((step,index)=><span key={index} className="flex min-w-0 items-center gap-1"><ChevronRight size={13}/><button type="button" className="max-w-56 truncate hover:underline" onClick={()=>{closeDrilldown();setPath(old=>old.slice(0,index+1));}}>{step.label}</button></span>)}{drilldown&&<span className="flex min-w-0 items-center gap-1"><ChevronRight size={13}/><span className="truncate font-medium">{detailTitle}</span></span>}</div>}
    <div className={`min-h-0 flex-1 flex-col ${drilldown?"hidden":"flex"}`}>
    {tab==="opportunities" ? <SalesOpportunitiesPanel managerIds={workManagerIds} onOpenSource={reference=>void openDrilldown(reference)}/> : tab==="payments" ? <PaymentImportPanel/> : tab==="equipment" ? <EquipmentPanel organizations={data?.filterOptions.organizations??[]} onOpenSource={reference=>void openDrilldown(reference)}/> : <>
    {!drillFilter&&<header className="shrink-0 border-b border-[var(--border)] bg-[var(--surface)] p-3">
      <div className="flex flex-wrap items-center gap-2">
        <h1 className="mr-2 text-base font-semibold">Аналитика</h1>
        <label className="text-xs">Период с<input type="date" aria-label="Период с" className="ml-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.dateFrom} onChange={e => setFilter(old => ({ ...old, dateFrom: e.target.value }))} /></label>
        <label className="text-xs">по<input type="date" aria-label="Период по" className="ml-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.dateTo} onChange={e => setFilter(old => ({ ...old, dateTo: e.target.value }))} /></label>
        <button type="button" aria-expanded={advanced} onClick={()=>setAdvanced(v=>!v)} className="flex items-center gap-1 rounded border border-[var(--border)] px-2 py-1 text-xs"><SlidersHorizontal size={13}/>Фильтры</button>
        <div className={`${advanced?"contents":"hidden"}`}><select aria-label="Аккаунт" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.accountKey} onChange={e => setFilter(old => ({ ...old, accountKey: e.target.value }))}><option value="">Все аккаунты</option>{accounts.map(account => { const key = JSON.stringify([account.host, account.port, account.login]); return <option key={key} value={key}>{account.login}</option>; })}</select>
        <select aria-label="Менеджер" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.managerId} onChange={e => setFilter(old => ({ ...old, managerId: e.target.value }))}><option value={PERSONAL_MANAGERS}>Моя рабочая область</option><option value="">Все менеджеры</option>{(data?.filterOptions.managers ?? []).map(manager => <option key={manager.id} value={manager.id}>{manager.name}</option>)}</select>
        <select aria-label="Организация" className="max-w-52 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.organizationId} onChange={e => setFilter(old => ({ ...old, organizationId: e.target.value }))}><option value="">Все организации</option>{(data?.filterOptions.organizations ?? []).map(org => <option key={org.id} value={org.id}>{org.name ?? "ИНН " + org.inn}</option>)}</select>
        <select aria-label="Тип документа" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.documentType} onChange={e => setFilter(old => ({ ...old, documentType: e.target.value }))}><option value="">Все типы</option><option value="proposal">Счета и КП вместе</option>{Object.entries(TYPE_LABELS).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select>
        <select aria-label="Валюта" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1 text-xs" value={filter.currency} onChange={e => setFilter(old => ({ ...old, currency: e.target.value }))}><option value="">Все валюты</option>{Array.from(new Set([...(data?.filterOptions.currencies ?? []), "RUB", "USD", "EUR"])).map(code => <option key={code} value={code}>{code}</option>)}</select>
        </div><button type="button" onClick={() => { setFilter(EMPTY_FILTER); setDrillFilter(null); }} className="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)]">Сбросить</button>
        <button type="button" disabled={loading} onClick={() => void load()} className="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)] disabled:opacity-50">{loading ? "Загрузка…" : "Обновить"}</button>
        <button type="button" disabled={aiLoading || loading || !data} onClick={() => void generateReport()} className="ml-auto rounded bg-[var(--accent)] px-3 py-1 text-xs text-[var(--on-accent)] disabled:opacity-50">{aiLoading ? "AI-отчёт…" : "AI-отчёт по выборке"}</button>
      </div>
      {data && <p className="mt-1 text-[10px] text-[var(--muted)]">Период: {data.resolvedPeriod.from ?? "всё время"}{data.resolvedPeriod.to ? ` — ${data.resolvedPeriod.to}` : ""} · {scopeLabel} · Суммы счетов не являются выручкой.</p>}
      {error && <p role="alert" className="mt-2 text-xs text-[var(--error)]">{error}</p>}
    </header>}
    <div className="min-h-0 flex-1 overflow-y-auto p-3">
      {!data&&loading&&<p role="status" className="text-sm text-[var(--muted)]">Загрузка аналитики…</p>}
      {!data && !loading && !error && <p className="text-sm text-[var(--muted)]">Нет данных аналитики.</p>}
      {data && <div className="space-y-3">
        {!drillFilter&&<div className="grid grid-cols-2 gap-2 lg:grid-cols-4">
          <MetricsCard title="Входящие заявки" onClick={()=>setDrillFilter({kind:"metric",metric:"requests",label:"Входящие заявки"})}><span className="text-2xl font-semibold">{metrics?.requests??0}</span><DeltaBadge value={data.comparison?.requests}/><p className="mt-1 text-[11px] text-[var(--muted)]">Распознанные запросы из писем и вложений</p></MetricsCard>
          <MetricsCard title="Отправленные счета и КП" onClick={()=>setDrillFilter({kind:"metric",metric:"proposals",label:"Отправленные счета и КП"})}><span className="text-2xl font-semibold">{(metrics?.issuedInvoices.count??0)+(metrics?.commercialOffers??0)}</span><p className="mt-1 text-[11px] text-[var(--muted)]">Документы, не уникальные сделки</p>{invoiceCurrencies.map(([code,total])=><p key={code} className="text-[11px] text-[var(--muted)]">Сумма счетов: {currency(total.totalMinor)} {code}</p>)}</MetricsCard>
          <MetricsCard title="Клиенты с документами" onClick={()=>setDrillFilter({kind:"clients",label:"Клиенты с документами"})}><span className="text-2xl font-semibold">{metrics?.organizationsCount??0}</span><p className="mt-1 text-[11px] text-[var(--muted)]">Уникальные карточки CRM в выбранном периоде</p></MetricsCard>
          <MetricsCard title="Документы без привязки к клиенту" onClick={()=>setDrillFilter({kind:"metric",metric:"unlinked",label:"Документы без организации"})}><span className="text-2xl font-semibold">{data.unlinkedFacts??0}</span><p className="mt-1 text-[11px] text-[var(--muted)]">Не учитываются в количестве клиентов</p></MetricsCard>
        </div>}

        {!drillFilter && data.receipts && <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="Подтверждённые поступления">
          <h2 className="text-sm font-medium">Подтверждённые поступления</h2>
          <p className="mt-1 text-[11px] text-[var(--muted)]">По дате проведения банком, независимо от даты счёта. Только точные связи из 1С; менеджер — текущий ответственный CRM. Не выручка и не задолженность.</p>
          {data.receipts.error ? <p role="alert" className="mt-2 text-xs text-[var(--error)]">{data.receipts.error}</p> : <>
            <div className="mt-2 flex flex-wrap gap-3">{Object.entries(data.receipts.totalsByCurrency ?? {}).map(([code, amount]) => <div key={code}><div className="text-lg font-semibold text-[var(--success)]">{currency(amount)} {code}</div></div>)}</div>
            <p className="text-xs text-[var(--muted)]">{data.receipts.count ?? 0} связанных поступлений в выбранном периоде.</p>
            {(data.receipts.count ?? 0)>0 && <>
              {([["byManager","По менеджерам"],["byOrganization","По организациям"]] as const).map(([key,label])=><details key={key} className="mt-2"><summary className="cursor-pointer text-xs font-medium">{label} ({data.receipts?.[key]?.length ?? 0})</summary><div className="divide-y divide-[var(--border)]">{data.receipts?.[key]?.map(row=><div key={row.id??"none"} className="flex flex-wrap justify-between gap-2 py-1.5 text-xs"><span>{row.name}</span><span>{Object.entries(row.totalsByCurrency).map(([code,amount])=>currency(amount)+" "+code).join(" · ")}</span></div>)}</div></details>)}
              <details className="mt-2"><summary className="cursor-pointer text-xs font-medium">Последние платежи ({data.receipts.recentPayments?.length ?? 0} из {data.receipts.count})</summary><div className="divide-y divide-[var(--border)]">{data.receipts.recentPayments?.map((payment,index)=><button type="button" key={index} onClick={()=>void openDrilldown(payment.reference)} className="flex w-full items-center gap-2 py-2 text-left text-xs hover:bg-[var(--hover)]"><span className="min-w-0 flex-1"><span className="block truncate">{payment.organizationName??"Организация не определена"} · счёт №{payment.number}</span><span className="text-[var(--muted)]">{payment.date} · документ 1С {payment.documentNumber}</span></span><span className="shrink-0">{currency(payment.amountMinor)} {payment.currency}</span><ChevronRight size={14}/></button>)}</div></details>
            </>}
          </>}
        </section>}

        {drillFilter?.kind==="clients"&&<section className="rounded-lg border border-[var(--border)] p-3"><div className="mb-2 flex justify-between text-sm font-medium">Клиенты ({data.topOrganizations.length})</div><div className="divide-y divide-[var(--border)]">{data.topOrganizations.map(org=><button key={org.organizationId} onClick={()=>setDrillFilter({kind:"organization",id:org.organizationId,label:org.organizationName??"Клиент"})} className="flex w-full items-center justify-between gap-2 border-b border-[var(--border)] p-2 text-left text-xs hover:bg-[var(--hover)]"><span>{org.organizationName??"Клиент"}{org.inn?` · ИНН ${org.inn}`:""}</span><span className="shrink-0">Заявок: {org.requests} · Счетов и КП: {org.invoiceCount+org.commercialOffers}</span><ChevronRight size={14}/></button>)}{!data.topOrganizations.length&&<p className="p-2 text-xs text-[var(--muted)]">Нет клиентов в выбранном периоде.</p>}</div></section>}
        {drillFilter && drillFilter.kind !== "review" && drillFilter.kind !== "clients" && drillFilter.kind !== "managers" && drillFilter.kind !== "report" && <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="Список документов">
          <div className="mb-2 flex items-center justify-between gap-2"><h2 className="text-sm font-medium">{drillFilter.label} · {visibleFacts.length} документов</h2></div>
          {data.factsTotal>data.facts.length&&<p className="mb-2 text-xs text-[var(--muted)]">Показаны данные из последних {data.facts.length} документов. Уточните период, чтобы увидеть остальные.</p>}<div className="space-y-1">{visibleFacts.map((fact, index) => <button key={fact.reference ?? index} type="button" onClick={() => fact.reference && void openDrilldown(fact.reference)} className="flex w-full items-center gap-2 rounded border border-[var(--border)] p-2 text-left text-xs hover:bg-[var(--hover)]"><span className="min-w-0 flex-1"><span className="block truncate font-medium">{TYPE_LABELS[fact.documentType ?? ""] ?? fact.documentType ?? "Документ"}{(fact.number??fact.externalNumber) ? ` №${String(fact.number??fact.externalNumber)}` : ""} · {fact.organizationName ?? "организация не определена"}</span><span className="block truncate text-[10px] text-[var(--muted)]">{fact.invoiceDate ?? (fact.dateUtc ? dateInput(fact.dateUtc) : "")}{fact.managerName ? ` · ${fact.managerName}` : ""}</span></span>{fact.totalMinor != null && <span className="shrink-0">{fact.currency} {currency(fact.totalMinor)}</span>}<ChevronRight size={14}/></button>)}{!visibleFacts.length && <p className="text-xs text-[var(--muted)]">Нет документов по выбранным условиям.</p>}</div>
        </section>}

        {!drillFilter && data.comparison && data.previousPeriod && <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 text-xs"><div className="mb-1 font-medium">Сравнение с предыдущим периодом ({data.previousPeriod.from} — {data.previousPeriod.to})</div><div className="flex flex-wrap gap-x-4 gap-y-1 text-[11px] text-[var(--muted)]">{Object.entries(data.comparison.issuedInvoiceTotalsByCurrency ?? {}).map(([code, item]) => <span key={code}>{code}: {currency(item.currentMinor)} / {currency(item.previousMinor)} <DeltaBadge value={{ delta: item.deltaMinor, percent: item.percent }} /></span>)}</div></div>}

        {!drillFilter&&<>
          <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
            <h2 className="mb-2 text-sm font-medium">Коммерческая активность</h2>
            <DynamicsChart data={data.dynamics} onSelect={bucket=>setDrillFilter({kind:"bucket",start:bucket.start,end:bucket.end,label:bucket.label})}/>
          </section>
          <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
            <button type="button" onClick={()=>setDrillFilter({kind:"managers",label:"По менеджерам"})} className="flex items-center gap-2 rounded-lg border border-[var(--border)] p-3 text-left hover:bg-[var(--hover)]"><Users size={18}/><span className="flex-1"><span className="block text-sm font-medium">По менеджерам</span><span className="text-xs text-[var(--muted)]">Заявки и предложения по ответственным</span></span><ChevronRight size={16}/></button>
            <button type="button" onClick={()=>setDrillFilter({kind:"review",label:"Проверка распознавания"})} className="flex items-center gap-2 rounded-lg border border-[var(--border)] p-3 text-left hover:bg-[var(--hover)]"><FileText size={18}/><span className="flex-1"><span className="block text-sm font-medium">Полнота данных</span><span className="text-xs text-[var(--muted)]">Учтено документов: {data.quality.includedFacts} · проверка по всей базе: {data.quality.reviewQueueCount}</span></span><ChevronRight size={16}/></button>
          </div>
          <p className="text-xs text-[var(--muted)]">Показатели основаны на распознанных документах, а не на всей переписке.</p>
        </>}
        {drillFilter?.kind==="managers"&&<section className="rounded-lg border border-[var(--border)] p-3"><h2 className="mb-2 text-sm font-medium">По менеджерам</h2>{data.byManager.map(manager=><button type="button" key={manager.managerId??"none"} onClick={()=>setDrillFilter({kind:"manager",id:manager.managerId,label:manager.managerName})} className="flex w-full items-center gap-3 border-b border-[var(--border)] p-3 text-left text-xs hover:bg-[var(--hover)]"><span className="flex-1 font-medium">{manager.managerName}</span><span>Заявок: {manager.requests}</span><span>Счетов и КП: {manager.invoiceCount+manager.commercialOffers}</span><ChevronRight size={14}/></button>)}{!data.byManager.length&&<p className="text-xs text-[var(--muted)]">Нет данных.</p>}</section>}
        {drillFilter?.kind==="review"&&<section className="space-y-3 rounded-lg border border-[var(--border)] p-3"><h2 className="text-sm font-medium">Проверка распознавания</h2><p className="text-xs text-[var(--muted)]">Здесь документы, которые система не смогла надёжно распознать. Это не список задач менеджера. Откройте документ, если нужно сверить результат с оригиналом.</p><p className="text-xs">Учтено в выборке: {data.quality.includedFacts} · исключено: {data.quality.excludedFacts}. Очередь по всей базе: {data.quality.reviewQueueCount}.</p>{data.quality.reviewQueueCount>data.quality.reviewQueue.length&&<p className="text-xs text-[var(--muted)]">Показаны первые {data.quality.reviewQueue.length} записей очереди.</p>}<div className="divide-y divide-[var(--border)]">{data.quality.reviewQueue.map((item,index)=><button type="button" key={index} disabled={!item.reference} onClick={()=>item.reference&&void openDrilldown(item.reference)} className="flex w-full items-center gap-2 p-2 text-left text-xs hover:bg-[var(--hover)] disabled:opacity-50"><FileText size={14}/><span className="min-w-0 flex-1"><span className="block truncate">{item.filename??(item.number?`Документ №${item.number}`:"Документ требует проверки")}</span><span className="text-[var(--muted)]">{(item.reasons??[]).map(reviewReason).join(" · ")}</span></span><ChevronRight size={14}/></button>)}</div><details><summary className="cursor-pointer text-xs text-[var(--muted)]">Техническая статистика</summary><pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words text-[11px]">{JSON.stringify(data.quality.coverage,null,2)}</pre></details></section>}
        {drillFilter?.kind==="report" && <section className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3" aria-label="AI-отчёт">
          <div className="mb-1 flex items-center justify-between gap-2"><h2 className="text-sm font-medium">AI-отчёт</h2></div>
          {aiLoading&&<p className="text-xs text-[var(--muted)]">Формируется отчёт…</p>}
          {aiError && <p role="alert" className="text-xs text-[var(--error)]">{aiError}</p>}
          {aiNotice && <p className="mb-2 text-[11px] text-[var(--muted)]">{aiNotice}</p>}
          {aiReport && <div className="grid grid-cols-1 gap-2 text-xs md:grid-cols-3">
            {([["facts", "Факты"], ["hypotheses", "Гипотезы"], ["recommendations", "Рекомендации"], ["trends", "Тенденции"], ["concentration", "Концентрация клиентов"], ["activityChanges", "Изменения активности"], ["growthPoints", "Точки роста"]] as const).map(([key, label]) => <div key={key} className="rounded border border-[var(--border)] p-2"><div className="mb-1 font-medium">{label}</div>{(aiReport.report[key] ?? []).length ? <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-[var(--text-secondary)]">{(aiReport.report[key] ?? []).map((line, index) => <li key={index}>{line}</li>)}</ul> : <p className="text-[11px] text-[var(--muted)]">—</p>}</div>)}
          </div>}
        </section>}
      </div>}
    </div>

    </>}
    </div>
    {drilldown&&<div className="min-h-0 flex-1 overflow-y-auto p-4">
      {drilldown.loading&&<p role="status" className="text-sm text-[var(--muted)]">Загрузка документа…</p>}
      {drilldown.error&&<p role="alert" className="text-sm text-[var(--error)]">{drilldown.error}</p>}
      {detail&&<div className="mx-auto max-w-5xl space-y-4">
        <header className="rounded-lg border border-[var(--border)] bg-[var(--surface)] p-4">
          <h1 className="text-lg font-semibold">{detailTitle}</h1>
          <div className="mt-1 text-sm">{selectedFact?.organizationName??"Клиент не подтверждён в CRM"}</div>
          <p className="mt-1 text-xs text-[var(--muted)]">{[selectedFact?.managerName,selectedFact?.invoiceDate??(selectedFact?.dateUtc?dateInput(selectedFact.dateUtc):record?.invoiceDate?String(record.invoiceDate):""),record?.classificationStatus==="verified"?"Проверено":record?.classificationStatus==="auto"?"Распознано автоматически":""].filter(Boolean).join(" · ")}</p>
          {selectedFact?.linkedRequest&&<p className="mt-2 text-xs text-[var(--muted)]">Связано с входящей заявкой по исходному письму.</p>}
          {!!selectedFact?.linkedProposals?.length&&<p className="mt-2 text-xs text-[var(--muted)]">Связанных счетов и КП: {selectedFact.linkedProposals.length} (в выбранной выборке).</p>}
          {record?.requestedDeliveryDate!=null&&<p className="mt-2 text-xs">Срок поставки: {String(record.requestedDeliveryDate)}</p>}
          {typeof record?.totalMinor==="number"&&<p className="mt-2 text-sm font-medium">Сумма: {currency(record.totalMinor)} {detailCurrency}</p>}
          {detail.payment&&<InvoicePaymentPanel payment={detail.payment}/>}
          <div className="mt-3 flex flex-wrap gap-2">{(detail.documents??[]).map((doc,index)=><button key={index} type="button" disabled={previewBusy||typeof doc.attachmentId!=="number"} onClick={()=>void previewOriginal(doc.attachmentId)} className="flex items-center gap-1.5 rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)] disabled:opacity-50"><Eye size={14}/>{String(doc.filename??"Открыть оригинал")}</button>)}{detail.messages?.length===1?<button type="button" onClick={()=>{const m=detail.messages![0];onOpenMail(m.login,m.header);closeDrilldown();}} className="flex items-center gap-1.5 rounded border border-[var(--border)] px-3 py-1.5 text-xs"><Mail size={14}/>Открыть письмо</button>:!!detail.messages?.length&&<button type="button" onClick={()=>setDetailTab("sources")} className="flex items-center gap-1.5 rounded border border-[var(--border)] px-3 py-1.5 text-xs"><Mail size={14}/>Письма ({detail.messages.length})</button>}</div>
          {previewError&&<p role="alert" className="mt-2 text-xs text-[var(--error)]">{previewError}</p>}
        </header>
        <nav className="flex gap-1 border-b border-[var(--border)]" aria-label="Содержимое документа">{([["items",`Позиции (${detail.items?.length??0})`],["sources","Письма и файлы"],["history","История и распознавание"]] as const).map(([key,label])=><button type="button" key={key} aria-pressed={detailTab===key} onClick={()=>setDetailTab(key)} className={`rounded-t px-3 py-2 text-xs ${detailTab===key?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}>{label}</button>)}</nav>
        {detailTab==="items"&&<section>{requirements.length>0&&<div className="mb-3 rounded-lg border border-[var(--border)] p-3"><h2 className="mb-2 text-sm font-medium">Что запросил клиент</h2><ul className="space-y-1 text-xs">{requirements.map((label:string)=><li key={label} className="flex items-center gap-2"><span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--accent)]"/>{label}</li>)}</ul><p className="mt-2 text-xs text-[var(--muted)]">Распознано из текста письма; выполнение требований пока не проверяется.</p></div>}<p className="mb-2 text-xs text-[var(--muted)]">Распознанные позиции. Перед подготовкой предложения сверяйте их с оригиналом.</p>{detail.items?.length?<div className="overflow-x-auto rounded-lg border border-[var(--border)]"><table className="w-full text-left text-xs"><thead className="bg-[var(--list)] text-[var(--muted)]"><tr><th className="p-2">№</th><th className="p-2">Наименование / артикул</th><th className="p-2 text-right">Кол-во</th><th className="p-2">Ед.</th>{detail.items.some(item=>typeof item.totalMinor==="number")&&<th className="p-2 text-right">Сумма</th>}</tr></thead><tbody>{detail.items.map((item,index)=><tr key={index} className="border-t border-[var(--border)]"><td className="p-2 text-[var(--muted)]">{index+1}</td><td className="break-words p-2">{String(item.name??item.rawDescription??"Не распознано")}{!!(item.article??item.code)&&<span className="block text-[var(--muted)]">{String(item.article??item.code)}</span>}</td><td className="p-2 text-right whitespace-nowrap">{String(item.quantity??"—")}</td><td className="p-2">{String(item.unit??"—")}</td>{detail.items!.some(row=>typeof row.totalMinor==="number")&&<td className="p-2 text-right whitespace-nowrap">{typeof item.totalMinor==="number"?`${currency(item.totalMinor)} ${detailCurrency}`:"—"}</td>}</tr>)}</tbody></table></div>:<p className="text-sm text-[var(--muted)]">Позиции не распознаны. Откройте исходное письмо или документ.</p>}</section>}
        {detailTab==="sources"&&<section className="space-y-3"><h2 className="text-sm font-medium">Письма</h2>{(detail.messages??[]).map((m,index)=><button type="button" key={index} onClick={()=>{onOpenMail(m.login,m.header);closeDrilldown();}} className="flex w-full items-center gap-2 rounded border border-[var(--border)] p-3 text-left text-xs hover:bg-[var(--hover)]"><Mail size={15}/><span className="flex-1">{String((m.header as Record<string,unknown>)?.subject??"Письмо")}<span className="block text-[var(--muted)]">{m.login}</span></span><ChevronRight size={14}/></button>)}{!detail.messages?.length&&<p className="text-xs text-[var(--muted)]">Связанные письма не найдены.</p>}<h2 className="text-sm font-medium">Файлы</h2>{(detail.documents??[]).map((doc,index)=><button type="button" key={index} disabled={previewBusy||typeof doc.attachmentId!=="number"} onClick={()=>void previewOriginal(doc.attachmentId)} className="flex w-full items-center gap-2 rounded border border-[var(--border)] p-3 text-left text-xs hover:bg-[var(--hover)] disabled:opacity-50"><FileText size={15}/><span className="flex-1">{String(doc.filename??"Документ")}</span><Eye size={15}/></button>)}{!detail.documents?.length&&<p className="text-xs text-[var(--muted)]">{textRequest?"Запрос содержится в тексте письма.":"Файл не найден."}</p>}</section>}
        {detailTab==="history"&&<section className="space-y-3"><p className="text-xs text-[var(--muted)]">Здесь можно проверить историю и качество распознавания. Эти данные не требуют действий, если результат верен.</p>{(detail.revisions??[]).map((revision,index)=><div key={index} className="rounded border border-[var(--border)] p-2 text-xs">{String(revision.invoiceDate??"")} · {typeof revision.totalMinor==="number"?currency(revision.totalMinor):"—"} {String(revision.currency??"")}</div>)}{detail.revisionCount!=null&&<p className="text-xs">Сохранено версий: {detail.revisionCount}</p>}{record?.customerName!=null&&<p className="text-xs">Название из документа (не проверено): {String(record.customerName)}</p>}<details><summary className="cursor-pointer text-xs text-[var(--muted)]">Технические данные распознавания</summary><pre className="mt-2 max-h-96 overflow-auto whitespace-pre-wrap break-words text-[11px]">{JSON.stringify(record,null,2)}</pre></details></section>}
      </div>}
    </div>}
  </section>;
}
