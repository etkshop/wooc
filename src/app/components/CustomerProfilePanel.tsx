"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { createLatestRequestGuard } from "../customerProfileRequests";
import { InvoicePaymentPanel, type InvoicePayment } from "./PaymentImportPanel";

type MessageRef = { login: string; header: Record<string, unknown>; direction?: string; date?: string; dateUtc?: number; subject?: string; preview?: string };
type CurrencyTotal = { count: number; totalMinor: number; averageMinor?: number };
type Bucket = { label: string; invoiceCount: number; invoiceTotalsByCurrency?: Record<string, CurrencyTotal>; commercialOffers: number; requests: number; contracts?: number; specifications?: number };
type RecentDoc = { reference: string; documentType: string; number: string | null; date: string | null; dateUtc: number; currency: string | null; totalMinor: number | null; isRevenue: boolean; document: { documentId: number; attachmentId: number; filename: string; mimeType: string; login?: string | null; header?: Record<string, unknown> | null } | null; message: MessageRef | null };
type Interest = { name: string; article: string | null; manufacturer: string | null; unit: string | null; lastQuantity: string | null; lastSeen: string | null; occurrences: number; sourceRefs: string[]; kinds: string[] };
type Category = { key: string; label: string; itemCount: number; examples?: string[]; basis?: string };
type Question = { caseKey: string; tab: string; type: string; title: string; reason: string; daysWaiting: number; dueDate: string | null; priority: { level?: string; reasons?: string[] }; status: string; reopened?: boolean; factReference?: string | null; primaryMessage?: MessageRef | null; latestMessage?: MessageRef | null };
type Profile = {
  organizationId: number;
  generatedAt: number;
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
    provider: string; model: string; cached: boolean; paidModelUsed: boolean; requiresReview?: boolean; canAutoSend?: boolean; canAutoChange?: boolean; webSearchUsed?: boolean;
    usage?: { totalTokens?: number };
    report: { summary?: string; historySummary?: string; interests: string[]; activityDynamics: string[]; opportunities: string[]; facts: string[]; hypotheses: string[]; recommendations: string[]; limitations?: string[] };
  };
};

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
  return <section className="rounded border border-[var(--border)] bg-[var(--surface)] p-2" aria-label={title}>
    <div className="mb-1.5 flex items-center gap-2"><h3 className="min-w-0 flex-1 text-[11px] font-semibold uppercase tracking-wide text-[var(--muted)]">{title}</h3>{action}</div>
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
  const [ai, setAi] = useState<{ loading: boolean; error: string; data: AiReportResponse | null } | null>(null);

  const load = useCallback(async (org: number, reset: boolean) => {
    const request = requestRef.current.begin();
    if (reset) { aiRef.current.cancel(); aiInFlight.current = false; setAi(null); setProfile(null); setLoading(true); }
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

  const runAiSummary = async () => {
    if (ai?.loading || aiInFlight.current) return;
    const org = orgId;
    const request = aiRef.current.begin();
    aiInFlight.current = true;
    setAi({ loading: true, error: "", data: null });
    try {
      const result = await invoke<AiReportResponse>("customer_ai_summary", { organizationId: org, force: false });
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

  if (loading && !profile) return <div className="space-y-2"><div className="h-16 animate-pulse rounded border border-[var(--border)] bg-[var(--surface)]" /><p className="text-[var(--muted)]">Загрузка обзора клиента…</p></div>;
  if (error && !profile) return <div className="rounded border border-[var(--error)] p-2"><p role="alert" className="text-[var(--error)]">{error}</p><button type="button" onClick={() => void load(orgId, true)} className="mt-1 rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]">Повторить</button></div>;
  if (!profile) return null;
  const cur = profile.commercial.issuedInvoices.totalsByCurrency ?? {};
  const currencyRows = Object.entries(cur);
  const aiData = ai?.data?.report ?? null;
  const aiInner = aiData?.report ?? null;

  return <div className="space-y-3">
    <div className="flex flex-wrap items-center gap-2">
      <button type="button" disabled={ai?.loading} onClick={() => void runAiSummary()} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)] disabled:opacity-50">{ai?.loading ? "AI-резюме…" : "AI-резюме клиента"}</button>
      <button type="button" onClick={() => void load(orgId, false)} className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]">Обновить обзор</button>
      <span className="text-[10px] text-[var(--muted)]">AI-резюме формируется только по кнопке; менеджер, заметки и статусы не изменяются; веб-поиск не запускается.</span>
    </div>
    {error && profile && <p role="alert" className="text-[var(--error)]">{error}</p>}

      <CustomerKind key={orgId} orgId={orgId} onOpenCheck={onOpenCheck}/>
      <Section title={`Требуют внимания (${profile.openQuestionsCount})`} action={profile.snoozedQuestionsCount > 0 ? <span className="text-[10px] text-[var(--muted)]">отложено: {profile.snoozedQuestionsCount}</span> : undefined}>
        {profile.openQuestions.length > 0 ? <div className="space-y-1">{profile.openQuestions.slice(0, 6).map(question => <div key={question.caseKey} className="rounded border border-[var(--border)] p-1.5">
          <div className="flex flex-wrap items-start gap-1.5">
            <span className={`shrink-0 rounded border px-1 text-[10px] ${PRIORITY_CLASS[question.priority?.level ?? "low"] ?? ""}`}>{PRIORITY_LABEL[question.priority?.level ?? "low"] ?? question.priority?.level ?? "—"}</span>
            <span className="min-w-0 flex-1 font-medium">{question.title}</span>
            <span className="shrink-0 text-[10px] text-[var(--muted)]">{question.daysWaiting} дн.</span>
          </div>
          <div className="mt-0.5 text-[10px] text-[var(--muted)]">{question.reason}</div>
          <div className="mt-1 flex flex-wrap gap-1">
            {question.primaryMessage && <button type="button" onClick={() => onOpenMail(question.primaryMessage!.login, question.primaryMessage!.header)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">Письмо</button>}
            {question.latestMessage && <button type="button" onClick={() => onOpenMail(question.latestMessage!.login, question.latestMessage!.header)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">Разговор</button>}
            <button type="button" onClick={() => onOpenControl(question.caseKey)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">В контроле</button>
          </div>
        </div>)}</div> : <p className="text-[11px] text-[var(--muted)]">Открытых коммерческих вопросов нет по доступным данным; это не подтверждает отсутствие оплат или завершение обсуждений.</p>}
        <p className="mt-1 text-[10px] text-[var(--muted)]">Статусы вопросов меняются только в разделе «Контроль».</p>
      </Section>

    <div className="grid grid-cols-1 gap-2 lg:grid-cols-3">
      <Section title="Переписка">
        <div className="flex flex-wrap gap-x-3 gap-y-1"><span>Входящих: <b>{profile.mail.incomingCount}</b></span><span>Исходящих: <b>{profile.mail.outgoingCount}</b></span><span>Всего: <b>{profile.mail.totalMessages}</b></span>{profile.mail.unknownDirectionCount > 0 && <span className="text-[var(--warning)]">Направление не определено: {profile.mail.unknownDirectionCount}</span>}</div>
        <p className="mt-1 text-[11px] text-[var(--muted)]">Период: {profile.mail.period.from ?? "—"} — {profile.mail.period.to ?? "—"}</p>
        {profile.mail.lastContact ? <div className="mt-1.5 rounded border border-[var(--border)] p-1.5">
          <div className="text-[10px] text-[var(--muted)]">Последний контакт · {fmtDateTime(profile.mail.lastContact.dateUtc)} · {profile.mail.lastContact.direction === "outgoing" ? "исходящее" : profile.mail.lastContact.direction === "incoming" ? "входящее" : "направление не определено"}</div>
          <div className="mt-0.5 truncate font-medium">{profile.mail.lastContact.subject || "(без темы)"}</div>
          <button type="button" onClick={() => onOpenMail(profile.mail.lastContact!.login, profile.mail.lastContact!.header)} className="mt-1 rounded border border-[var(--border)] px-2 py-0.5 text-[11px] hover:bg-[var(--hover)]">Открыть письмо</button>
        </div> : <p className="mt-1 text-[var(--muted)]">Связанных писем в локальном архиве нет.</p>}
        <div className="mt-1.5 flex gap-1.5">{onOpenHistory && <button type="button" onClick={onOpenHistory} className="rounded border border-[var(--border)] px-2 py-0.5 text-[11px] hover:bg-[var(--hover)]">История писем</button>}{onOpenDocs && <button type="button" onClick={onOpenDocs} className="rounded border border-[var(--border)] px-2 py-0.5 text-[11px] hover:bg-[var(--hover)]">Документы</button>}</div>
        <p className="mt-1 text-[10px] text-[var(--muted)]">Учитываются только локально сохранённые письма по подтверждённым связям CRM.</p>
      </Section>

      <Section title="Коммерческие показатели">
        <div className="flex flex-wrap gap-x-3 gap-y-1"><span>Выставленных счетов: <b>{profile.commercial.issuedInvoices.count}</b></span><span>КП: <b>{profile.commercial.commercialOffers}</b></span><span>Заявок: <b>{profile.commercial.requests}</b></span></div>
        {currencyRows.length > 0 ? <div className="mt-1 space-y-0.5 text-[11px]">{currencyRows.map(([code, total]) => <div key={code}><b>{code}</b>: {fmtMoneyMinor(total.totalMinor)} · счетов {total.count}{total.averageMinor != null ? ` · средняя ${fmtMoneyMinor(total.averageMinor)}` : ""}</div>)}<div className="text-[10px] text-[var(--muted)]">Суммы по валютам раздельно; это не выручка. Версии и дубликаты не суммируются.</div></div> : <p className="mt-1 text-[11px] text-[var(--muted)]">Выставленных счетов с суммами нет.</p>}
        <details className="mt-2"><summary className="cursor-pointer text-[11px] text-[var(--muted)]">Динамика и период активности</summary><MiniDynamics rows={profile.commercial.dynamics} /><div className="text-[10px] text-[var(--muted)]">Период активности: {profile.commercial.activityPeriod ? `${profile.commercial.activityPeriod.from} — ${profile.commercial.activityPeriod.to}` : "нет датированных фактов"}</div></details>
      </Section>

      <Section title="Проверка контрагента" action={<button type="button" onClick={onOpenCheck} className="rounded border border-[var(--border)] px-2 py-0.5 text-[10px] hover:bg-[var(--hover)]">{profile.counterparty.hasReport ? "Открыть проверку" : "Проверить"}</button>}>
        {profile.counterparty.hasReport ? <div className="space-y-1 text-[11px]">
          <div>Проверено: {fmtDateTime(profile.counterparty.checkedAt)} · {profile.counterparty.cacheStatus === "fresh" ? "актуально" : "устарело"}</div>
          <div>Статус: {profile.counterparty.legalStatus ?? "нет данных"} · факторов риска: {profile.counterparty.risksCount ?? 0}{profile.counterparty.highRisksCount ? ` (высоких: ${profile.counterparty.highRisksCount})` : ""}</div>
          <div className="text-[10px] text-[var(--muted)]">Отчёт сохранён в SQLite и доступен без интернета; подробности — во вкладке проверки.</div>
        </div> : <p className="text-[11px] text-[var(--muted)]">Проверка контрагента ещё не выполнялась. Откройте вкладку «Проверка контрагента» и запустите её вручную.</p>}
      </Section>
    </div>

    <Section title="Оплаты по счетам">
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
        <p className="mt-1 text-[10px] text-[var(--muted)]">За весь локальный архив. Только точные связи с импортом 1С; отсутствие оплаты не означает задолженность. Не выручка.</p>
      </> : <p className="text-[11px] text-[var(--muted)]">Нет данных об оплатах. Обновите обзор.</p>}
    </Section>

    <div>
      <Section title={`Интересы клиента (${profile.interests.length})`}>
        {profile.interestCategories.length > 0 && <div className="mb-1.5 flex flex-wrap gap-1">{profile.interestCategories.map(category => <span key={category.key} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px]" title={category.basis}>{category.label}: {category.itemCount}</span>)}</div>}
        {profile.interests.length > 0 ? <ul className="space-y-1">{profile.interests.slice(0, 8).map((item, index) => <li key={`${item.name}-${index}`} className="rounded border border-[var(--border)] p-1.5">
          <div className="font-medium">{item.name}</div>
          <div className="text-[10px] text-[var(--muted)]">{[item.article ? `арт. ${item.article}` : "", item.manufacturer ? item.manufacturer : "", item.occurrences ? `встреч: ${item.occurrences}` : "", item.lastQuantity ? `последнее кол-во: ${item.lastQuantity} ${item.unit ?? ""}` : "", item.lastSeen ? `последний раз: ${item.lastSeen}` : ""].filter(Boolean).join(" · ")}</div>
          {item.sourceRefs.length > 0 && <details className="mt-1 text-[10px] text-[var(--muted)]"><summary className="cursor-pointer">Источники ({item.sourceRefs.length})</summary><div className="flex flex-wrap gap-1 break-all">{item.sourceRefs.slice(0, 4).map(ref => <span key={ref}>{ref}</span>)}</div></details>}
        </li>)}</ul> : <p className="text-[11px] text-[var(--muted)]">Подтверждённые товарные позиции в счетах/заявках/КП не найдены; интересы клиента не определены.</p>}
        <p className="mt-1 text-[10px] text-[var(--muted)]">Интересы и категории — локальная эвристика по подтверждённым позициям, не подтверждённая потребность и не данные о парке оборудования.</p>
      </Section>

    </div>

    <Section title="Последние коммерческие документы" action={<div className="flex gap-1">{onOpenDocs && <button type="button" onClick={onOpenDocs} className="rounded border border-[var(--border)] px-2 py-0.5 text-[10px] hover:bg-[var(--hover)]">Все документы</button>}</div>}>
      {profile.commercial.recentDocuments.length > 0 ? <div className="space-y-1">{profile.commercial.recentDocuments.slice(0, 6).map(doc => <div key={doc.reference} className="flex flex-wrap items-center gap-1.5 rounded border border-[var(--border)] p-1.5">
        <span className="min-w-0 flex-1"><span className="font-medium">{TYPE_LABEL[doc.documentType] ?? doc.documentType}{doc.number ? ` №${doc.number}` : ""}</span><span className="ml-1 text-[10px] text-[var(--muted)]">{doc.date ?? ""}{doc.currency && doc.totalMinor != null ? ` · ${doc.currency} ${fmtMoneyMinor(doc.totalMinor)}` : ""}{doc.documentType === "payment_invoice" ? " · не выручка" : ""}</span></span>
        {doc.document?.header && <button type="button" onClick={() => onOpenDocument(doc.document!.login || doc.message?.login || "", doc.document!.header!, doc.document!.attachmentId)} className="max-w-40 truncate rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]" title={`Документ: ${doc.document!.filename}`}>Документ: {doc.document!.filename}</button>}
        {doc.message && <button type="button" onClick={() => onOpenMail(doc.message!.login, doc.message!.header)} className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] hover:bg-[var(--hover)]">Письмо</button>}
      </div>)}</div> : <p className="text-[11px] text-[var(--muted)]">Коммерческих документов по организации в канонической модели пока нет.</p>}
    </Section>

    {ai && <Section title="AI-резюме клиента">
      {ai.loading && <p role="status" className="text-[11px] text-[var(--muted)]">Формируется по локальным агрегатам и ограниченным подтверждённым источникам…</p>}
      {ai.error && <p role="alert" className="text-[var(--error)]">{ai.error}</p>}
      {aiData && aiInner && <div className="space-y-2">
        <div className="flex flex-wrap items-center gap-2 text-[10px] text-[var(--muted)]">
          <span className="font-medium text-[var(--text)]">AI-резюме, требуется проверка человеком</span>
          <span>{aiData.provider} · {aiData.model}{aiData.cached ? " · из кеша" : ""}{aiData.paidModelUsed ? " · платная/аналитическая модель" : ""}</span>
          <span>Веб-поиск не запускался; менеджер, заметки и статусы не изменены.</span>
        </div>
        {aiInner.summary && <p>{aiInner.summary}</p>}
        {aiInner.historySummary && <p><span className="text-[var(--muted)]">История сотрудничества: </span>{aiInner.historySummary}</p>}
        <div className="grid grid-cols-1 gap-2 md:grid-cols-3">
          {([["facts", "Факты"], ["hypotheses", "Гипотезы"], ["recommendations", "Рекомендации"]] as const).map(([key, label]) => <div key={key} className="rounded border border-[var(--border)] p-1.5">
            <div className="mb-1 font-medium">{label}</div>
            {(aiInner[key] ?? []).length ? <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-[var(--text-secondary)]">{(aiInner[key] ?? []).map((line, index) => <li key={index}>{line}</li>)}</ul> : <span className="text-[var(--muted)]">—</span>}
          </div>)}
        </div>
        <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
          {([["interests", "Коммерческие интересы"], ["activityDynamics", "Динамика активности"], ["opportunities", "Потенциальные возможности"]] as const).map(([key, label]) => <div key={key} className="rounded border border-[var(--border)] p-1.5">
            <div className="mb-1 font-medium">{label}</div>
            {(aiInner[key] ?? []).length ? <ul className="list-disc space-y-0.5 pl-4 text-[11px] text-[var(--text-secondary)]">{(aiInner[key] ?? []).map((line, index) => <li key={index}>{line}</li>)}</ul> : <span className="text-[var(--muted)]">—</span>}
          </div>)}
        </div>
        {(aiInner.limitations?.length ?? 0) > 0 && <ul className="list-disc space-y-0.5 pl-4 text-[10px] text-[var(--muted)]">{aiInner.limitations!.map((line, index) => <li key={index}>{line}</li>)}</ul>}
      </div>}
    </Section>}

    {profile.limitations.length > 0 && <details className="rounded border border-[var(--border)] p-2 text-[10px] text-[var(--muted)]">
      <summary className="cursor-pointer text-[11px]">Полнота данных и ограничения ({profile.limitations.length})</summary>
      <ul className="mt-1 list-disc space-y-0.5 pl-4">{profile.limitations.map((line, index) => <li key={index}>{line}</li>)}</ul>
      {profile.dataQuality.deduplication && <p className="mt-1">Дедупликация: {profile.dataQuality.deduplication}</p>}
      {profile.dataQuality.manualControlLinks ? <p>Ручных связей в контроле: {profile.dataQuality.manualControlLinks}.</p> : null}
      <p className="mt-1">{profile.disclaimer}</p>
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
