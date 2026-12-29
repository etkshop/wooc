"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowDownLeft, ArrowUpRight, Mail, RefreshCw, Sparkles, ShieldCheck, ChevronRight } from "lucide-react";
import { createLatestRequestGuard } from "../customerProfileRequests";
import HelpHint from "./HelpHint";
import { InvoicePaymentPanel, type InvoicePayment } from "./PaymentImportPanel";

type MessageRef = { login: string; header: Record<string, unknown>; direction?: string; date?: string; dateUtc?: number; subject?: string; preview?: string };
type CurrencyTotal = { count: number; totalMinor: number; averageMinor?: number };
type Bucket = { label: string; invoiceCount: number; invoiceTotalsByCurrency?: Record<string, CurrencyTotal>; commercialOffers: number; requests: number; contracts?: number; specifications?: number };
type RecentDoc = { reference: string; documentType: string; number: string | null; date: string | null; dateUtc: number; currency: string | null; totalMinor: number | null; isRevenue: boolean; document: { documentId: number; attachmentId: number; filename: string; mimeType: string; login?: string | null; header?: Record<string, unknown> | null } | null; message: MessageRef | null };
type Interest = { name: string; article: string | null; manufacturer: string | null; unit: string | null; lastQuantity: string | null; lastSeen: string | null; occurrences: number; sourceRefs: string[]; kinds: string[] };
type Category = { key: string; label: string; itemCount: number; examples?: string[]; basis?: string };
type Question = { caseKey: string; tab: string; type: string; title: string; reason: string; daysWaiting: number; dueDate: string | null; priority: { level?: string; reasons?: string[] }; status: string; reopened?: boolean; factReference?: string | null; primaryMessage?: MessageRef | null; latestMessage?: MessageRef | null };
type MemoryState = { processed: number; total: number; batchProcessed?: number; sources: { messageId: string; date: string; direction: string; subject: string; login?: string | null; header?: Record<string, unknown> | null; facts: {kind: string; quote: string}[] }[] };
type Profile = {
  organizationId: number;
  generatedAt: number;
  memory?: MemoryState;
  organization: { id: number; inn: string; kpp: string | null; ogrn: string | null; name: string | null; shortName: string | null; manager: { id: number; name: string } | null; notesCount: number };
  mail: { totalMessages: number; incomingCount: number; outgoingCount: number; unknownDirectionCount: number; period: { from: string | null; to: string | null }; lastContact: (MessageRef & { date: string | null; subject: string | null }) | null; recentMessages: MessageRef[]; limitations?: string };
  commercial: {
    issuedInvoices: { count: number; totalsByCurrency: Record<string, CurrencyTotal>; isRevenue?: boolean };
    invoiceFacturaUpd?: { count: number };
    commercialOffers: number; requests: number; contracts: number; specifications: number;
    activityPeriod: { from: string; to: string } | null;
    dynamics: Bucket[]; dynamicsGranularity?: string | null;
    recentDocuments: RecentDoc[]; isRevenue?: boolean;
    paymentSummary?: { error?: string; invoiceCount?: number; totalsByCurrency?: Record<string, { issuedMinor: number; receivedMinor: number; coveredMinor: number; invoiceCount: number; matchedInvoiceCount: number }>; recentInvoices?: { reference: string; number: string; date: string; currency: string; totalMinor: number; payment: InvoicePayment }[] };
  };
  interests: Interest[];
  interestCategories: Category[];
  openQuestions: Question[];
  openQuestionsCount: number; snoozedQuestionsCount: number; closedQuestionsCount: number;
  counterparty: { hasReport: boolean; reportId?: number; checkedAt?: number; expiresAt?: number; cacheStatus?: string; status?: string; legalStatus?: string | null; risksCount?: number; highRisksCount?: number; sourcesCount?: number; webSearchUsed?: boolean; limitations?: string[] };
  dataQuality: { includedFacts?: number; excludedFacts?: number; reviewQueueCount?: number; manualControlLinks?: number; deduplication?: string };
  limitations: string[];
  disclaimer: string;
};
type AiReportResponse = {
  report: {
    provider: string; providerName?: string; model: string; cached: boolean; paidModelUsed: boolean; requiresReview?: boolean; canAutoSend?: boolean; canAutoChange?: boolean; webSearchUsed?: boolean;
    usage?: { totalTokens?: number };
    report: { summary?: string; historySummary?: string; paymentInsights?: string[]; communicationPreferences?: string[]; currentSituation?: string[]; interests: string[]; activityDynamics: string[]; opportunities: string[]; facts: string[]; hypotheses: string[]; recommendations: string[]; limitations?: string[] };
  };
};

// Never expose internal connection identifiers as a provider's name.
const providerLabel=(provider:string,name?:string)=>name?.trim()||(provider==="zveno"?"Zveno.ai":provider==="mock"?"Локальная демонстрация":"Внешний AI");
const LEGAL_STATUS:Record<string,string>={ACTIVE:"Действующая",LIQUIDATING:"В процессе ликвидации",LIQUIDATED:"Ликвидирована",REORGANIZING:"В процессе реорганизации",BANKRUPT:"Банкротство"};
function SummaryList({title,items}:{title:string;items?:string[]}){
  const lines=Array.from(new Set((items??[]).map(line=>line.trim()).filter(line=>line&&line!=="—")));
  if(!lines.length)return null;
  return <div className="space-y-1"><h4 className="text-xs font-semibold">{title}</h4><ul className="list-disc space-y-1 pl-4 leading-relaxed">{lines.map(line=><li key={line} className="break-words">{line}</li>)}</ul></div>;
}

const TYPE_LABEL: Record<string, string> = { payment_invoice: "Счёт", invoice_factura_upd: "Счёт-фактура/УПД", commercial_offer: "КП", request: "Заявка", contract: "Договор", specification: "Спецификация" };
const PRIORITY_LABEL: Record<string, string> = { high: "Высокий", medium: "Средний", low: "Низкий" };
const PRIORITY_CLASS: Record<string, string> = { high: "border-[var(--error)] text-[var(--error)]", medium: "border-[var(--warning)] text-[var(--warning)]", low: "border-[var(--border)] text-[var(--muted)]" };
const fmtMoneyMinor = (minor: number) => (minor / 100).toLocaleString("ru-RU", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const fmtDateTime = (unix?: number | null) => unix ? new Date(unix * 1000).toLocaleString("ru-RU") : "—";

function MiniDynamics({ rows }: { rows: Bucket[] }) {
  const data = rows.slice(-12);
  if (!data.length) return <p className="text-[11px] text-[var(--muted)]">Динамика по периодам отсутствует: нет датированных коммерческих фактов.</p>;
  const max = Math.max(1, ...data.map(b => b.invoiceCount));
  const width = 320;
  const step = width / data.length;
  return <svg role="img" aria-label="Коммерческая динамика по периодам" viewBox={`0 0 ${width} 70`} className="h-16 w-full">
    {data.map((bucket, index) => {
      const h = Math.round((bucket.invoiceCount / max) * 42);
      return <g key={`${bucket.label}-${index}`}>
        <rect x={index * step + 2} y={50 - h} width={Math.max(2, step - 4)} height={h} rx="1.5" fill="#2563eb" opacity={bucket.invoiceCount > 0 ? 0.85 : 0.18}><title>{`${bucket.label}: счетов ${bucket.invoiceCount}, КП ${bucket.commercialOffers}, заявок ${bucket.requests}`}</title></rect>
        <text x={index * step + step / 2} y={64} fontSize="7" textAnchor="middle" fill="var(--muted)">{bucket.label.length > 7 ? bucket.label.slice(5) : bucket.label}</text>
      </g>;
    })}
  </svg>;
}

function Section({ title, action, children }: { title: string; action?: React.ReactNode; children: React.ReactNode }) {
  return <section className="min-w-0 space-y-2 border-t border-[var(--border)] pt-3" aria-label={title}>
    <div className="flex items-center gap-2"><h3 className="min-w-0 flex-1 text-sm font-semibold text-[var(--text)]">{title}</h3>{action}</div>
    {children}
  </section>;
}

export default function CustomerProfilePanel({ orgId, onOpenMail, onOpenDocument, onOpenControl, onOpenCheck, onOpenHistory, onOpenDocs, onError }: {
  orgId: number;
  onOpenMail: (login: string, header: unknown) => void;
  onOpenDocument: (login: string, header: unknown, attachmentId: number) => void;
  onOpenControl: (caseKey: string) => void;
  onOpenCheck: () => void;
  onOpenHistory?: () => void;
  onOpenDocs?: () => void;
  onError?: (message: string) => void;
}) {
  const [profile, setProfile] = useState<Profile | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const requestRef = useRef(createLatestRequestGuard());
  const aiRef = useRef(createLatestRequestGuard());
  const aiInFlight = useRef(false);
  const [memoryBusy,setMemoryBusy]=useState(false);
  const [memoryNotice,setMemoryNotice]=useState("");
  const [memoryError,setMemoryError]=useState("");
  const [ai, setAi] = useState<{ loading: boolean; error: string; data: AiReportResponse | null } | null>(null);

  const load = useCallback(async (org: number, reset: boolean) => {
    const request = requestRef.current.begin();
    if (reset) { aiRef.current.cancel(); aiInFlight.current = false; setMemoryBusy(false); setMemoryNotice(""); setMemoryError(""); setAi(null); setProfile(null); setLoading(true); }
    setError("");
    try {
      const next = await invoke<Profile>("customer_profile", { organizationId: org });
      if (!requestRef.current.isCurrent(request)) return;
      setProfile(next);
    } catch (cause) {
      if (!requestRef.current.isCurrent(request)) return;
      const message = String(cause);
      setError(message);
      onError?.(message);
    } finally {
      if (requestRef.current.isCurrent(request)) setLoading(false);
    }
  }, [onError]);

  useEffect(() => {
    aiInFlight.current = false;
    setAi(null);
    void load(orgId, true);
    return () => {
      requestRef.current.cancel();
      aiRef.current.cancel();
      aiInFlight.current = false;
    };
  }, [orgId, load]);

  const runAiSummary = async (freeOnly = false) => {
    if (ai?.loading || aiInFlight.current) return;
    const org = orgId;
    const request = aiRef.current.begin();
    aiInFlight.current = true;
    setAi({ loading: true, error: "", data: null });
    try {
      const result = await invoke<AiReportResponse>("customer_ai_summary", { organizationId: org, force: false, freeOnly });
      if (aiRef.current.isCurrent(request) && org === orgId) {
        aiInFlight.current = false;
        setAi({ loading: false, error: "", data: result });
      }
    } catch (cause) {
      if (aiRef.current.isCurrent(request)) {
        aiInFlight.current = false;
        setAi({ loading: false, error: String(cause), data: null });
      }
    }
  };

  const refreshMemory = async () => {
    if (aiInFlight.current) return;
    const request=aiRef.current.begin();
    aiInFlight.current=true;setMemoryBusy(true);setMemoryNotice("");setMemoryError("");
    try {
      const memory=await invoke<MemoryState>("customer_memory_refresh",{organizationId:orgId});
      if (!aiRef.current.isCurrent(request)) return;
      setProfile(prev=>prev?.organizationId===orgId?{...prev,memory}:prev);
      setMemoryNotice(memory.batchProcessed?`Обработано писем: ${memory.batchProcessed}. Запустите AI-анализ для обновления выводов.`:"Нет доступных новых писем с читаемым локальным текстом.");
      if(memory.batchProcessed) setAi(null);
    } catch(cause) { if(aiRef.current.isCurrent(request)) setMemoryError(String(cause)); }
    finally { if(aiRef.current.isCurrent(request)){aiInFlight.current=false;setMemoryBusy(false);} }
  };

  if (loading && !profile) return <div className="space-y-2"><div className="h-16 animate-pulse rounded border border-[var(--border)] bg-[var(--surface)]" /><p className="text-[var(--muted)]">Загрузка обзора клиента…</p></div>;
  if (error && !profile) return <div className="rounded border border-[var(--error)] p-2"><p role="alert" className="text-[var(--error)]">{error}</p><button type="button" onClick={() => void load(orgId, true)} className="mt-1 rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]">Повторить</button></div>;
  if (!profile || profile.organizationId !== orgId) return null;
  const cur = profile.commercial.issuedInvoices.totalsByCurrency ?? {};
  const currencyRows = Object.entries(cur);
  const aiData = ai?.data?.report ?? null;
  const aiInner = aiData?.report ?? null;

  const hasCommercial=profile.commercial.issuedInvoices.count+profile.commercial.commercialOffers+profile.commercial.requests+profile.commercial.contracts+profile.commercial.specifications+(profile.commercial.invoiceFacturaUpd?.count??0)>0;
  const paymentData=profile.commercial.paymentSummary;
  const hasPayments=!!paymentData&&(!!paymentData.error||!!paymentData.invoiceCount||Object.keys(paymentData.totalsByCurrency??{}).length>0||!!paymentData.recentInvoices?.length);
  const recent=profile.mail.recentMessages.length?profile.mail.recentMessages.slice(0,4):profile.mail.lastContact?[profile.mail.lastContact]:[];
  const directionLabel=(direction?:string)=>direction==="outgoing"?"Исходящее":direction==="incoming"?"Входящее":"Направление неизвестно";

  return <div className="min-w-0 space-y-3">
    <div className="flex flex-wrap items-center gap-2">
      <h2 className="mr-auto text-base font-semibold">Обзор работы</h2>
      <button type="button" disabled={ai?.loading||memoryBusy} onClick={()=>void runAiSummary()} className="ui-button"><Sparkles size={14}/>{ai?.loading?"Анализ…":"AI-анализ клиента"}</button>
      <button type="button" aria-label="Обновить обзор" title="Обновить обзор" onClick={()=>void load(orgId,false)} className="ui-icon"><RefreshCw size={15}/></button>
    </div>
    {error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
    <div className="grid grid-cols-2 gap-3 rounded-lg bg-[var(--hover)] p-3 sm:grid-cols-4" aria-label="Подтверждённая активность">
      {[[profile.mail.totalMessages,"Письма",onOpenHistory],[profile.commercial.requests,"Заявки",onOpenDocs],[profile.commercial.commercialOffers,"КП",onOpenDocs],[profile.commercial.issuedInvoices.count,"Счета",onOpenDocs]].map(([value,label,action])=>
        <div key={String(label)} className="min-w-0"><button type="button" disabled={!action} onClick={typeof action==="function"?action:undefined} className="block text-left disabled:opacity-100"><span className="block text-xl font-semibold tabular-nums">{String(value)}</span><span className="text-[11px] text-[var(--muted)]">{String(label)}</span></button></div>)}
    </div>
    {profile.openQuestionsCount>0||profile.openQuestions.length>0?<><Section title={`Требует внимания (${profile.openQuestionsCount})`} action={<><HelpHint label="Коммерческий контроль">Вопросы найдены по локальным данным. Отсутствие найденного ответа не доказывает, что ответа не было.</HelpHint>{profile.snoozedQuestionsCount>0&&<span className="text-[11px] text-[var(--muted)]">Отложено: {profile.snoozedQuestionsCount}</span>}</>}>
        {profile.openQuestions.length > 0 ? <div className="space-y-1">{profile.openQuestions.slice(0, 6).map(question => <div key={question.caseKey} className="border-b border-[var(--border)] py-2 last:border-b-0">
          <div className="flex flex-wrap items-start gap-1.5">
            <span className={`shrink-0 rounded border px-1 text-[10px] ${PRIORITY_CLASS[question.priority?.level ?? "low"] ?? ""}`}>{PRIORITY_LABEL[question.priority?.level ?? "low"] ?? question.priority?.level ?? "—"}</span>
            <span className="min-w-0 flex-1 font-medium">{question.title}</span>
            <span className="shrink-0 text-[10px] text-[var(--muted)]">{question.daysWaiting} дн. с события</span>
          </div>
          <div className="mt-0.5 text-[10px] text-[var(--muted)]">{question.reason}</div>
          <div className="mt-1 flex flex-wrap gap-1">
            {question.primaryMessage && <button type="button" onClick={() => onOpenMail(question.primaryMessage!.login, question.primaryMessage!.header)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">Письмо</button>}
            {question.latestMessage && <button type="button" onClick={() => onOpenMail(question.latestMessage!.login, question.latestMessage!.header)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">Последнее письмо</button>}
            <button type="button" onClick={() => onOpenControl(question.caseKey)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">В контроле</button>
          </div>
        </div>)}</div> : <p className="text-[11px] text-[var(--muted)]">Открытых коммерческих вопросов нет по доступным данным; это не подтверждает отсутствие оплат или завершение обсуждений.</p>}
      </Section></>:<div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--muted)]"><span className="inline-flex items-center gap-1">Нет найденных открытых вопросов</span>{profile.snoozedQuestionsCount>0&&<span>· Отложено: {profile.snoozedQuestionsCount}</span>}</div>}
    <Section title="Последняя переписка" action={onOpenHistory&&<button type="button" onClick={onOpenHistory} className="inline-flex items-center gap-1 text-[var(--accent)] hover:underline">Все письма <ChevronRight size={13}/></button>}>
      <p className="text-[11px] text-[var(--muted)]">Входящие: {profile.mail.incomingCount} · Исходящие: {profile.mail.outgoingCount}{profile.mail.unknownDirectionCount>0?" · Не определено: "+profile.mail.unknownDirectionCount:""}</p>
      {recent.length?<div className="divide-y divide-[var(--border)]">{recent.map((message,index)=><button type="button" key={index} onClick={()=>onOpenMail(message.login,message.header)} className="flex w-full min-w-0 items-center gap-2 rounded-md py-2 text-left hover:bg-[var(--hover)]">
        <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-[var(--hover)] text-[var(--muted)]">{message.direction==="incoming"?<ArrowDownLeft size={17}/>:message.direction==="outgoing"?<ArrowUpRight size={17}/>:<Mail size={16}/>}</span>
        <span className="min-w-0 flex-1"><span className="block truncate font-medium">{message.subject||"Без темы"}</span><span className="block truncate text-[11px] text-[var(--muted)]">{directionLabel(message.direction)} · {message.dateUtc?fmtDateTime(message.dateUtc):message.date||"Дата неизвестна"}</span></span><ChevronRight size={14} className="shrink-0 text-[var(--muted)]"/>
      </button>)}</div>:<p className="text-[var(--muted)]">Связанных писем пока нет.</p>}
    </Section>
    {profile.memory&&<details className="rounded border border-[var(--border)] p-2 text-xs">
      <summary className="cursor-pointer font-medium">AI-память · {profile.memory.processed} из {profile.memory.total} писем</summary>
      <div className="mt-2 space-y-2">
        <div className="flex items-center gap-1 text-[var(--muted)]"><span>Нужна настроенная бесплатная модель.</span><HelpHint label="AI-память">До 3 локальных писем за запрос. Передаются ограниченные фрагменты текста. Неизменённые письма повторно не обрабатываются.</HelpHint></div>
        <button type="button" className="ui-button" disabled={memoryBusy||ai?.loading||profile.memory.processed>=profile.memory.total} onClick={()=>void refreshMemory()}>{memoryBusy?"Анализ истории…":"Обработать следующую порцию"}</button>
        {memoryNotice&&<p role="status">{memoryNotice}</p>}{memoryError&&<p role="alert" className="break-words text-[var(--error)]">{memoryError}</p>}
        {profile.memory.sources.slice(0,6).map(source=><div key={source.messageId} className="space-y-1 border-t border-[var(--border)] pt-2">
          <div className="flex items-center gap-2"><span className="text-[var(--muted)]">{source.date} · {directionLabel(source.direction)}</span>{source.login&&source.header&&<button type="button" className="ui-button" onClick={()=>onOpenMail(source.login!,source.header!)}>Письмо</button>}</div>
          <p className="break-words font-medium">{source.subject}</p>{source.facts.map((fact,i)=><p key={i} className="break-words">«{fact.quote}»</p>)}
        </div>)}
      </div>
    </details>}
    {ai&&<Section title="AI-анализ клиента" action={<span className="text-[11px] text-[var(--muted)]">{aiData?.cached?"Сохранённый результат":""}</span>}>
      {ai.loading&&<p role="status" className="text-[var(--muted)]">Анализ подтверждённых данных клиента…</p>}
      {ai.error&&<div className="space-y-2"><p role="alert" className="break-words text-[var(--error)]">{ai.error}</p><button type="button" className="ui-button" onClick={()=>void runAiSummary()}><RefreshCw size={14}/> Повторить анализ</button> <HelpHint label="Повтор анализа">Используется выбранная модель. Повтор выполняется вручную и может расходовать лимит платных запросов.</HelpHint></div>}
      {aiData&&aiInner&&<div className="space-y-3">
        <p className="text-[11px] text-[var(--muted)] break-words">{providerLabel(aiData.provider,aiData.providerName)} · {aiData.model} · Требуется проверка</p>
        {aiInner.summary?.trim()&&<p className="break-words text-sm font-medium leading-relaxed">{aiInner.summary}</p>}
        <SummaryList title="Что происходит сейчас" items={aiInner.currentSituation}/>
        <SummaryList title="Что сделать дальше" items={aiInner.recommendations}/>
        <SummaryList title="Что интересует клиента" items={aiInner.interests}/>
        <SummaryList title="Счета и подтверждённые оплаты" items={aiInner.paymentInsights}/>
        <SummaryList title="Возможности сотрудничества (гипотезы)" items={aiInner.opportunities}/>
        <div className="flex flex-wrap gap-2">{onOpenDocs&&<button type="button" className="ui-button" onClick={onOpenDocs}>Документы клиента <ChevronRight size={13}/></button>}{onOpenHistory&&<button type="button" className="ui-button" onClick={onOpenHistory}>Переписка <ChevronRight size={13}/></button>}</div>
        <SummaryList title="Факты" items={aiInner.facts}/>
        <details className="border-t border-[var(--border)] pt-2">
          <summary className="cursor-pointer text-[var(--muted)]">Подробности и источники анализа</summary>
          <div className="mt-3 space-y-3 text-xs">
            {aiInner.historySummary?.trim()&&<div><h4 className="font-semibold">История сотрудничества</h4><p className="break-words">{aiInner.historySummary}</p></div>}
            <SummaryList title="Предположения" items={aiInner.hypotheses}/>
            <SummaryList title="Динамика сотрудничества" items={aiInner.activityDynamics}/>
            <SummaryList title="Требования и предпочтения" items={aiInner.communicationPreferences}/>
            <SummaryList title="Ограничения" items={aiInner.limitations}/>
            <p className="text-[var(--muted)]">Источник: локальные агрегаты, подтверждённые товарные позиции, привязанные оплаты и краткие фрагменты писем. Полные PDF и оригиналы вложений в этом режиме не передаются. AI не меняет CRM и не запускает веб-поиск.</p>
            <p className="break-all text-[11px] text-[var(--muted)]">{providerLabel(aiData.provider,aiData.providerName)} · {aiData.model}{aiData.paidModelUsed?" · потенциально платный запрос":""}{aiData.cached?" · из кеша":""}{!aiData.cached&&aiData.usage?.totalTokens?" · токенов: "+aiData.usage.totalTokens:""}</p>
          </div>
        </details>
      </div>}
    </Section>}
    {hasCommercial&&<Section title="Выставленные счета" action={<><HelpHint label="Суммы счетов">Суммы подтверждённых исходящих счетов, не выручка. Валюты не суммируются.</HelpHint>{onOpenDocs&&<button type="button" onClick={onOpenDocs} className="text-[var(--accent)] hover:underline">Документы →</button>}</>}>
      {currencyRows.map(([code,total])=><div key={code} className="flex flex-wrap items-baseline gap-2"><strong className="text-base tabular-nums">{fmtMoneyMinor(total.totalMinor)} {code}</strong><span className="text-[var(--muted)]">выставлено · {total.count} сч.</span></div>)}
      <p className="text-[11px] text-[var(--muted)]">Договоры: {profile.commercial.contracts} · Спецификации: {profile.commercial.specifications}{profile.commercial.invoiceFacturaUpd?.count?" · УПД/счета-фактуры: "+profile.commercial.invoiceFacturaUpd.count:""}. Суммы счетов — не выручка.</p>
      {!!profile.commercial.dynamics.length&&<details><summary className="cursor-pointer text-[var(--muted)]">Динамика выставления счетов</summary><MiniDynamics rows={profile.commercial.dynamics}/><p className="text-[11px] text-[var(--muted)]">{profile.commercial.activityPeriod?profile.commercial.activityPeriod.from+" — "+profile.commercial.activityPeriod.to:""}</p></details>}
    </Section>}
    {hasPayments&&<><Section title="Оплаты по счетам" action={<HelpHint label="Оплаты">Только точные связи с импортом 1С за весь локальный архив. Отсутствие найденной оплаты не означает задолженность. Переплаты не увеличивают покрытие.</HelpHint>}>
      {profile.commercial.paymentSummary?.error ? <p role="alert" className="text-[11px] text-[var(--error)]">Не удалось загрузить оплаты: {profile.commercial.paymentSummary.error}</p> : profile.commercial.paymentSummary ? <>
        {Object.entries(profile.commercial.paymentSummary.totalsByCurrency ?? {}).map(([code, total]) => {
          const percent = total.issuedMinor > 0 ? Math.max(0, Math.min(100, Math.round(100 * total.coveredMinor / total.issuedMinor))) : null;
          return <div key={code} className="mb-2 rounded border border-[var(--border)] p-2 text-[11px]">
            <div className="grid grid-cols-2 gap-2"><div><div className="text-[var(--muted)]">Выставлено · {code}</div><b>{fmtMoneyMinor(total.issuedMinor)}</b></div><div><div className="text-[var(--muted)]">Связанные поступления · {code}</div><b className="text-[var(--success)]">{fmtMoneyMinor(total.receivedMinor)}</b></div></div>
            {percent !== null && <><div className="mt-2 h-1.5 overflow-hidden rounded bg-[var(--border)]"><div className="h-full rounded bg-[var(--success)]" style={{width: percent + "%"}}/></div><p className="mt-1 text-[var(--muted)]">{percent}% суммы покрыто связанными оплатами (переплаты не увеличивают покрытие).</p></>}
            <p className="text-[var(--muted)]">Счета с найденными оплатами: {total.matchedInvoiceCount} из {total.invoiceCount}</p>
          </div>;
        })}
        {!profile.commercial.paymentSummary.invoiceCount && <p className="text-[11px] text-[var(--muted)]">Подтверждённых исходящих счетов нет.</p>}
        {!!profile.commercial.paymentSummary.recentInvoices?.length && <details className="mt-1"><summary className="cursor-pointer text-[11px]">Последние счета и платежи</summary><div className="mt-1 space-y-1">{profile.commercial.paymentSummary.recentInvoices.map(invoice => <div key={invoice.reference} className="rounded border border-[var(--border)] p-1.5"><div className="mb-1 font-medium">№{invoice.number} · {invoice.date} · {fmtMoneyMinor(invoice.totalMinor)} {invoice.currency}</div><InvoicePaymentPanel payment={invoice.payment}/></div>)}</div></details>}
        <p className="mt-1 text-[11px] text-[var(--muted)]">Отсутствие найденной оплаты не означает долг.</p>
      </> : <p className="text-[11px] text-[var(--muted)]">Нет данных об оплатах. Обновите обзор.</p>}
    </Section></>}
    {!!profile.interests.length&&<details className="border-t border-[var(--border)] pt-3"><summary className="cursor-pointer font-medium">Оборудование в документах ({profile.interests.length})</summary><div className="mt-2">
      <Section title="Товарные позиции">
        {profile.interestCategories.length > 0 && <div className="mb-1.5 flex flex-wrap gap-1">{profile.interestCategories.map(category => <span key={category.key} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px]" title={category.basis}>{category.label}: {category.itemCount}</span>)}</div>}
        {profile.interests.length > 0 ? <ul className="space-y-1">{profile.interests.slice(0, 8).map((item, index) => <li key={`${item.name}-${index}`} className="border-b border-[var(--border)] py-2 last:border-b-0">
          <div className="font-medium">{item.name}</div>
          <div className="text-[10px] text-[var(--muted)]">{[item.article ? `арт. ${item.article}` : "", item.manufacturer ? item.manufacturer : "", item.occurrences ? `встреч: ${item.occurrences}` : "", item.lastQuantity ? `последнее кол-во: ${item.lastQuantity} ${item.unit ?? ""}` : "", item.lastSeen ? `последний раз: ${item.lastSeen}` : ""].filter(Boolean).join(" · ")}</div>
          {item.sourceRefs.length > 0 && <details className="mt-1 text-[10px] text-[var(--muted)]"><summary className="cursor-pointer">Источники ({item.sourceRefs.length})</summary><div className="flex flex-wrap gap-1 break-all">{item.sourceRefs.slice(0, 4).map(ref => <span key={ref}>{ref}</span>)}</div></details>}
        </li>)}</ul> : <p className="text-[11px] text-[var(--muted)]">Подтверждённые товарные позиции в счетах/заявках/КП не найдены; интересы клиента не определены.</p>}
        <p className="mt-1 text-[10px] text-[var(--muted)]">Интересы и категории — локальная эвристика по подтверждённым позициям, не подтверждённая потребность и не данные о парке оборудования.</p>
      </Section>

    </div></details>}
    {!!profile.commercial.recentDocuments.length&&<><Section title="Последние коммерческие документы" action={<div className="flex gap-1">{onOpenDocs && <button type="button" onClick={onOpenDocs} className="rounded border border-[var(--border)] px-2 py-0.5 text-[10px] hover:bg-[var(--hover)]">Все документы</button>}</div>}>
      {profile.commercial.recentDocuments.length > 0 ? <div className="space-y-1">{profile.commercial.recentDocuments.slice(0, 6).map(doc => <div key={doc.reference} className="flex flex-wrap items-center gap-2 border-b border-[var(--border)] py-2 last:border-b-0">
        <span className="min-w-0 flex-1"><span className="font-medium">{TYPE_LABEL[doc.documentType] ?? doc.documentType}{doc.number ? ` №${doc.number}` : ""}</span><span className="ml-1 text-[10px] text-[var(--muted)]">{doc.date ?? ""}{doc.currency && doc.totalMinor != null ? ` · ${doc.currency} ${fmtMoneyMinor(doc.totalMinor)}` : ""}{doc.documentType === "payment_invoice" ? " · не выручка" : ""}</span></span>
        {doc.document?.header && <button type="button" onClick={() => onOpenDocument(doc.document!.login || doc.message?.login || "", doc.document!.header!, doc.document!.attachmentId)} className="max-w-40 truncate rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]" title={`Документ: ${doc.document!.filename}`}>Документ: {doc.document!.filename}</button>}
        {doc.message && <button type="button" onClick={() => onOpenMail(doc.message!.login, doc.message!.header)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">Письмо</button>}
      </div>)}</div> : <p className="text-[11px] text-[var(--muted)]">Коммерческих документов по организации в канонической модели пока нет.</p>}
    </Section></>}
    {!hasCommercial&&!profile.commercial.recentDocuments.length&&!profile.interests.length&&!hasPayments&&<p className="border-t border-[var(--border)] pt-3 text-[var(--muted)]">Коммерческие документы и товарные позиции пока не найдены в подтверждённых данных.{onOpenDocs&&<button type="button" onClick={onOpenDocs} className="ml-1 text-[var(--accent)] hover:underline">Открыть документы →</button>}</p>}
    <div className="flex min-w-0 items-center gap-2 border-t border-[var(--border)] pt-3">
      <ShieldCheck size={17} className="shrink-0 text-[var(--muted)]"/><div className="min-w-0 flex-1"><div className="font-medium">Проверка контрагента</div><div className="text-[11px] text-[var(--muted)]">{profile.counterparty.hasReport?`${profile.counterparty.cacheStatus==="fresh"?"Актуальная проверка":"Проверка устарела"} · ${LEGAL_STATUS[profile.counterparty.legalStatus??""]??"статус не определён"} · риски: ${profile.counterparty.risksCount??"не определены"}${profile.counterparty.highRisksCount?" (высоких: "+profile.counterparty.highRisksCount+")":""}`:"Ещё не выполнялась"}</div></div><button type="button" onClick={onOpenCheck} className="ui-button shrink-0">{profile.counterparty.hasReport?"Отчёт":"Проверить"}</button>
    </div>
    <details className="border-t border-[var(--border)] pt-3"><summary className="cursor-pointer font-medium">Профиль клиента</summary><div className="mt-2"><CustomerKind key={orgId} orgId={orgId} onOpenCheck={onOpenCheck}/></div></details>

    {profile.limitations.length > 0 && <details className="border-t border-[var(--border)] pt-3 text-[11px] text-[var(--muted)]">
      <summary className="cursor-pointer text-[11px]">Полнота данных и ограничения ({profile.limitations.length})</summary>
      <ul className="mt-1 list-disc space-y-0.5 pl-4">{profile.limitations.map((line, index) => <li key={index}>{line}</li>)}</ul>
      {profile.dataQuality.deduplication && <p className="mt-1">Дедупликация: {profile.dataQuality.deduplication}</p>}
      {profile.dataQuality.manualControlLinks ? <p>Ручных связей в контроле: {profile.dataQuality.manualControlLinks}.</p> : null}
      <p className="mt-1">{profile.disclaimer}</p><p className="mt-1">Учитываются только локальные подтверждённые связи. Отсутствие оплаты не означает задолженность. AI запускается по кнопке, без веб-поиска и без изменения CRM.</p>
    </details>}
  </div>;
}

type CustomerKindValue={kind:string;source:"manual"|"hypothesis"|"none";reason:string;codes?:string[];updatedAt?:number};
const KIND_LABELS:Record<string,string>={consumer:"Конечный потребитель",strategic_intermediary:"Стратегический посредник",occasional_intermediary:"Случайный посредник",intermediary:"Возможный профильный посредник",unknown:"Профиль не определён"};
function CustomerKind({orgId,onOpenCheck}:{orgId:number;onOpenCheck:()=>void}){
  const [data,setData]=useState<CustomerKindValue|null>(null);
  const [editing,setEditing]=useState(false);
  const [kind,setKind]=useState("unknown");
  const [reason,setReason]=useState("");
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState("");
  useEffect(()=>{let active=true;void invoke<CustomerKindValue>("customer_profile_kind",{organizationId:orgId}).then(v=>{if(active)setData(v);}).catch(e=>{if(active)setError(String(e));});return()=>{active=false;};},[orgId]);
  const save=async(value:string|null)=>{if(busy)return;setBusy(true);setError("");try{setData(await invoke<CustomerKindValue>("customer_set_profile_kind",{organizationId:orgId,kind:value,reason}));setEditing(false);}catch(e){setError(String(e));}finally{setBusy(false);}};
  return <Section title="Профиль клиента" action={<button type="button" disabled={busy} onClick={()=>{setKind(data?.source==="manual"?data.kind:"unknown");setReason(data?.source==="manual"?data.reason:"");setEditing(v=>!v);}} className="text-[var(--accent)] hover:underline">{editing?"Отмена":"Уточнить"}</button>}>
    {data?<><p className="font-medium">{KIND_LABELS[data.kind]??KIND_LABELS.unknown}</p><p className="text-[var(--muted)]">{data.source==="manual"?"Подтверждено менеджером":data.source==="hypothesis"?"Предположение по ОКВЭД":"Недостаточно данных"} · {data.reason}</p>{!!data.codes?.length&&<p className="text-[var(--muted)]">ОКВЭД: {data.codes.join(", ")}</p>}{data.updatedAt&&<p className="text-[var(--muted)]">{fmtDateTime(data.updatedAt)}</p>}{data.source!=="manual"&&<button type="button" onClick={onOpenCheck} className="text-[var(--accent)] hover:underline">Проверка контрагента →</button>}</>:!error?<p>Загрузка профиля…</p>:null}
    {editing&&<div className="mt-2 space-y-2"><select aria-label="Тип клиента" value={kind} onChange={e=>setKind(e.target.value)} className="w-full rounded border border-[var(--border)] bg-[var(--input)] p-2">{["consumer","strategic_intermediary","occasional_intermediary","unknown"].map(k=><option key={k} value={k}>{KIND_LABELS[k]}</option>)}</select><textarea aria-label="Основание классификации" value={reason} onChange={e=>setReason(e.target.value)} maxLength={500} placeholder="На каком основании определён профиль?" className="w-full rounded border border-[var(--border)] bg-[var(--input)] p-2"/><div className="flex gap-2"><button type="button" disabled={busy||!reason.trim()} onClick={()=>void save(kind)} className="rounded border border-[var(--border)] px-2 py-1 disabled:opacity-50">Сохранить</button>{data?.source==="manual"&&<button type="button" disabled={busy} onClick={()=>void save(null)} className="text-[var(--accent)] hover:underline">Снять ручную отметку</button>}</div></div>}
    {error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
    <p className="mt-1 text-[var(--muted)]">Профиль не подтверждает закупки и не меняет ответственного менеджера.</p>
  </Section>;
}
