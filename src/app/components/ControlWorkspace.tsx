"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { PERSONAL_MANAGERS, managerFilter } from "../workManagerScope";
import { Check, Clock, ChevronDown, ChevronRight, Mail, SlidersHorizontal, Plus } from "lucide-react";
import TasksPanel, { TaskModal, type TaskSeed, type TaskNavigationState } from "./TasksPanel";
import HelpHint from "./HelpHint";

type Account = { host: string; port: number; login: string };
export type ControlNavigationState={workspace:"control"|"tasks";filter:FilterState;queryInput:string;selectedKey:string|null;page:number;advanced:boolean;tasks?:TaskNavigationState};
type FilterState = { tab: string; status: string; accountKey: string; managerId: string; organizationId: string; currency: string; dateFrom: string; dateTo: string; query: string; sort: string };
type PublicMessage = { login: string; header: Record<string, unknown>; direction?: string; dateUtc?: number; messageId?: string };
type CandidateOrg = { organizationId: number; organizationName: string | null; inn: string | null; decision: string | null };
type ControlCase = {
  caseKey: string;
  tab: "invoices" | "requests" | "discussions";
  type: string;
  title: string;
  reasonCode: string;
  reason: string;
  baseDate: string | null;
  dateUtc: number;
  dueDate: string | null;
  dueState: string;
  daysWaiting: number;
  priority: { level: "high" | "medium" | "low"; score: number; reasons: string[] };
  organizationId: number | null;
  organizationName: string | null;
  organizationInn: string | null;
  organizationLinkStatus: string;
  organizationLinkConfirmed: boolean;
  organizationCandidates: CandidateOrg[];
  managerId: number | null;
  managerName: string | null;
  confirmedInvoices: { reference: string; number: string | null; currency: string; totalMinor: number; invoiceDate: string | null }[];
  totalsByCurrency: Record<string, number>;
  isRevenue: boolean;
  eventFingerprint: string;
  status: string;
  storedStatus: string | null;
  reopened: boolean;
  statusReason: string | null;
  snoozedUntil: number | null;
  note: string | null;
  primaryMessage: PublicMessage | null;
  latestMessage: PublicMessage | null;
  conversation: { threadKey: string | null; messageCount: number; latestMessage: PublicMessage | null };
  messages: PublicMessage[];
  documents: { documentId: number; attachmentId: number; filename: string; mimeType: string; messageId: string | null; login: string; header: Record<string, unknown> | null }[];
  accountKeys: string[];
  factReference: string | null;
  sourceFactType: string | null;
  noteDisclaimer: string;
};
type ControlData = {
  summary: {
    tabs: Record<string, number>;
    statuses: Record<string, number>;
    confirmedInvoicesByCurrency: Record<string, number>;
    filteredCount: number;
    coverage: { invoices?: { includedFacts?: number; canonicalFacts?: number }; salesFacts?: { includedFacts?: number; canonicalFacts?: number } } | null;
  };
  cases: ControlCase[];
  filterOptions: {
    accounts: string[];
    managers: { id: number; name: string; active: boolean }[];
    organizations: { id: number; name: string | null; inn: string; managerId: number | null; managerName: string | null }[];
    currencies: string[];
  };
  note: string;
};
type AiResult = {
  result: {
    provider: string;
    model: string;
    cached: boolean;
    paidModelUsed: boolean;
    canAutoSend: boolean;
    canAutoClose: boolean;
    report: { summary: string; facts: string[]; hypotheses: string[]; recommendations: string[]; suggestedPriority: string; priorityReason: string };
  };
};

const EMPTY_FILTER: FilterState = { tab: "all", status: "active", accountKey: "", managerId: PERSONAL_MANAGERS, organizationId: "", currency: "", dateFrom: "", dateTo: "", query: "", sort: "priority" };
const TABS: { key: string; label: string }[] = [
  { key: "all", label: "Все" },
  { key: "invoices", label: "Счета" },
  { key: "requests", label: "Заявки" },
  { key: "discussions", label: "Открытые вопросы" },
];
const NEXT_ACTION:Record<string,{title:string;description:string;action:string}>={
  no_outgoing_response_after_request:{title:"Проверить ответ на заявку",description:"В локальной переписке не найден связанный ответ на заявку.",action:"Открыть заявку"},
  client_message_without_reply:{title:"Проверить переписку",description:"Связанный ответ на последнее письмо клиента не найден.",action:"Открыть письмо"},
  client_followup_without_reply:{title:"Проверить ответ на уточнение",description:"Клиент прислал дополнительный вопрос; связанный ответ не найден.",action:"Открыть уточнение"},
  no_incoming_after_invoice:{title:"Проверить реакцию на счёт",description:"После отправки счёта не найден ответ клиента. Оплата неизвестна.",action:"Открыть переписку"},
  no_incoming_after_outgoing_document:{title:"Уточнить реакцию клиента",description:"После отправки документа не найден ответ клиента.",action:"Открыть переписку"},
};
const PRIORITY_LABEL: Record<string, string> = { high: "Высокий", medium: "Средний", low: "Низкий" };
const PRIORITY_CLASS: Record<string, string> = {
  high: "border-[var(--error)] text-[var(--error)]",
  medium: "border-[var(--warning)] text-[var(--warning)]",
  low: "border-[var(--border)] text-[var(--muted)]",
};
const STATUS_LABEL: Record<string, string> = { active: "В работе", reopened: "Переоткрыт", snoozed: "Отложен", done: "Обработано" };
const LINK_LABEL: Record<string, string> = { known: "организация из документа", derived_verified: "связь CRM подтверждена", confirmed_manual: "связь подтверждена вручную", ambiguous: "организация неоднозначна", unlinked: "организация не определена" };

const money = (minor: number) => (minor / 100).toLocaleString("ru-RU", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const dateText = (unix: number | null | undefined) => (unix && unix > 0 ? new Date(unix * 1000).toLocaleDateString("ru-RU") : "");

export default function ControlWorkspace({ accounts, onOpenMail, onOpenDocument, onOpenOrganization, focusCaseKey, onFocusHandled, initialTaskSeed, initialTaskStatus, workManagerIds, taskSummary,navigationState,onNavigationState }: {
  navigationState?:ControlNavigationState|null;
  onNavigationState?:(state:ControlNavigationState)=>void;
  accounts: Account[];
  workManagerIds: number[];
  taskSummary?: {open:number;overdue:number;reminders:number}|null;
  onOpenMail: (login: string, header: unknown) => void;
  onOpenDocument: (login: string, header: unknown, attachmentId: number) => void;
  onOpenOrganization: (id: number) => void;
  initialTaskSeed?: TaskSeed | null;
  initialTaskStatus?: string;
  focusCaseKey?: string | null;
  onFocusHandled?: () => void;
}) {
  const restored=useRef(navigationState).current;
  const navCallback=useRef(onNavigationState);navCallback.current=onNavigationState;
  const taskNavigation=useRef(restored?.tasks);
  const [workspace,setWorkspace]=useState<"control"|"tasks">(restored?.workspace??(initialTaskSeed||initialTaskStatus?"tasks":"control"));
  const [obligations,setObligations]=useState<{caseKey:string;loading:boolean;error?:string;sourceMessageId?:string;candidates?:{title:string;quote:string}[]}|null>(null);
  const obligationsPending=useRef(false);
  const extractObligations=async(caseKey:string)=>{
    if(obligationsPending.current)return;
    obligationsPending.current=true;setObligations({caseKey,loading:true});
    try{
      const data=await invoke<{sourceMessageId:string;candidates:{title:string;quote:string}[]}>("control_task_obligations",{caseKey});
      if(mounted.current)setObligations({caseKey,loading:false,...data});
    }catch(cause){if(mounted.current)setObligations({caseKey,loading:false,error:String(cause)});}
    finally{obligationsPending.current=false;}
  };
  const [modalTask,setModalTask]=useState<TaskSeed|null>(null);
  const [selectedKey,setSelectedKey]=useState<string|null>(restored?.selectedKey??null);
  const [page,setPage]=useState(restored?.page??0);
  const [queryInput,setQueryInput]=useState(restored?.queryInput??"");
  const [dataScope,setDataScope]=useState("");
  const [advanced,setAdvanced]=useState(restored?.advanced??false);
  const [taskSeed,setTaskSeed]=useState<TaskSeed|null>(initialTaskSeed??null);
  const [taskEditorKey,setTaskEditorKey]=useState(0);
  const [filter, setFilter] = useState<FilterState>(restored?.filter??EMPTY_FILTER);
  const [ready, setReady] = useState(!!restored);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [data, setData] = useState<ControlData | null>(null);
  const [busyKey, setBusyKey] = useState("");
  const [snoozeDays, setSnoozeDays] = useState<Record<string, number>>({});
  const [aiState, setAiState] = useState<{ caseKey: string; loading: boolean; error: string; data: AiResult | null } | null>(null);
  const requestRef = useRef(0);
  const aiRequestRef = useRef(0);
  const aiPending = useRef(false);
  const actionPending = useRef(false);
  const mounted = useRef(false);

  useEffect(() => {
    if(restored)return;
    let active = true;
    void invoke<string | null>("load_setting", { key: "control-filters" }).then(raw => {
      if (!active) return;
      if (raw) {
        try {
          const parsed = JSON.parse(raw);
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            const saved = Object.fromEntries(Object.entries(parsed).filter(([key]) => key in EMPTY_FILTER).map(([key, value]) => [key, typeof value === "string" ? value : ""]));
            // Old installations defaulted to all managers. Adopt the personal scope once.
            if(parsed.version!==2 && !saved.managerId) saved.managerId=PERSONAL_MANAGERS;
            setFilter({ ...EMPTY_FILTER, ...saved });
            setQueryInput(saved.query??"");
          }
        } catch { /* ignore malformed saved filters */ }
      }
      setReady(true);
    }).catch(() => { if (active) setReady(true); });
    return () => { active = false; };
  }, []);

  const lastSavedManager=useRef<string|null>(null);
  useEffect(() => {
    if (!ready || /^(request_no_response|invoice_reaction|open_discussion):/.test(filter.query)) return;
    const managerChanged=lastSavedManager.current!==filter.managerId;
    lastSavedManager.current=filter.managerId;
    void invoke("save_setting", { key: "control-filters", payload: JSON.stringify({...filter,version:2}) }).then(()=>{if(managerChanged)window.dispatchEvent(new Event("barabachka-control-changed"));}).catch(() => {});
  }, [filter, ready]);

  const payload = useMemo(() => ({
    tab: filter.tab === "all" ? null : filter.tab,
    status: filter.status || "active",
    accountKey: filter.accountKey || null,
    ...managerFilter(filter.managerId,workManagerIds),
    organizationId: filter.organizationId ? Number(filter.organizationId) : null,
    currency: filter.currency || null,
    dateFrom: filter.dateFrom || null,
    dateTo: filter.dateTo || null,
    query: filter.query.trim() || null,
    sort: filter.sort || "priority",
  }), [filter,workManagerIds]);

  const scopeKey=JSON.stringify(payload);
  const currentData=dataScope===scopeKey?data:null;
  const previousScope=useRef(scopeKey);
  useEffect(()=>{if(previousScope.current!==scopeKey){previousScope.current=scopeKey;setPage(0);setSelectedKey(null);}},[scopeKey]);
  const publishNavigation=()=>navCallback.current?.({workspace,filter,queryInput,selectedKey,page,advanced,tasks:taskNavigation.current});
  const navSnapshot=useRef(publishNavigation);navSnapshot.current=publishNavigation;
  useEffect(()=>{if(ready)navSnapshot.current();},[ready,workspace,filter,queryInput,selectedKey,page,advanced]);
  const load = useCallback(async (refresh=false) => {
    const request = ++requestRef.current;
    setLoading(true);
    setError("");
    try {
      const next = await invoke<ControlData>("control_list", { filter: {...payload,refresh} });
      if (request === requestRef.current) {setData(next);setDataScope(scopeKey);setPage(old=>Math.min(old,Math.max(0,Math.ceil(next.cases.length/40)-1)));}
      if(refresh)window.dispatchEvent(new Event("barabachka-control-changed"));
    } catch (cause) {
      if (request === requestRef.current) setError(String(cause));
    } finally {
      if (request === requestRef.current) setLoading(false);
    }
  }, [payload,scopeKey]);

  const latestLoad = useRef(load);
  useEffect(() => { latestLoad.current = load; }, [load]);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; requestRef.current++; aiRequestRef.current++; };
  }, []);
  useEffect(() => {
    if (ready && workspace==="control") void load();
    return () => { requestRef.current++; };
  }, [ready, load, workspace]);
  useEffect(() => {
    if (!ready || workspace!=="control") return;
    const update=()=>void latestLoad.current();
    window.addEventListener("barabachka-control-snapshot",update);
    return ()=>window.removeEventListener("barabachka-control-snapshot",update);
  }, [ready,workspace]);

  useEffect(() => {
    if (!ready || !focusCaseKey) return;
    setWorkspace("control");
    setFilter({ ...EMPTY_FILTER, tab: "all", status: "all", sort: "priority", managerId: "", query: focusCaseKey });setQueryInput(focusCaseKey);
    onFocusHandled?.();
    // Only react to a newly supplied focus target.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready, focusCaseKey]);

  const act = async (caseKey: string, action: string, snoozeUntil?: number) => {
    if (actionPending.current) return;
    actionPending.current = true;
    setBusyKey(caseKey);
    setError("");
    try {
      await invoke("control_update", { caseKey, action, snoozeUntil: snoozeUntil ?? null, note: null });
      window.dispatchEvent(new Event("barabachka-control-changed"));
      if (mounted.current) await latestLoad.current();
    } catch (cause) { if (mounted.current) setError(String(cause)); }
    finally { actionPending.current = false; if (mounted.current) setBusyKey(""); }
  };

  const decideLink = async (caseKey: string, organizationId: number, decision: "confirmed" | "rejected") => {
    if (actionPending.current) return;
    actionPending.current = true;
    setBusyKey(caseKey);
    setError("");
    try {
      await invoke("control_link_decision", { caseKey, organizationId, decision, note: null });
      window.dispatchEvent(new Event("barabachka-control-changed"));
      if (mounted.current) await latestLoad.current();
    } catch (cause) { if (mounted.current) setError(String(cause)); }
    finally { actionPending.current = false; if (mounted.current) setBusyKey(""); }
  };

  const analyze = async (caseKey: string) => {
    if (aiPending.current) return;
    aiPending.current = true;
    const request = ++aiRequestRef.current;
    setAiState({ caseKey, loading: true, error: "", data: null });
    try {
      const result = await invoke<AiResult>("control_ai_analyze", { caseKey, force: false });
      if (request === aiRequestRef.current) setAiState(old => old && old.caseKey === caseKey ? { caseKey, loading: false, error: "", data: result } : old);
    } catch (cause) {
      if (request === aiRequestRef.current) setAiState(old => old && old.caseKey === caseKey ? { caseKey, loading: false, error: String(cause), data: null } : old);
    } finally { aiPending.current = false; }
  };

  const createTask=(item:ControlCase)=>{
    setModalTask({title:((NEXT_ACTION[item.reasonCode]?.title??"Проверить вопрос")+": "+item.title).slice(0,300),organizationId:item.organizationLinkConfirmed?item.organizationId:null,managerId:item.organizationLinkConfirmed?item.managerId:null,sourceMessageId:item.primaryMessage?.messageId??null,sourceCaseKey:item.caseKey,priority:item.priority.level});
  };
  const acceptObligation=(item:ControlCase,candidate:{title:string;quote:string},sourceMessageId:string)=>{
    setModalTask({title:candidate.title,organizationId:item.organizationLinkConfirmed?item.organizationId:null,managerId:item.organizationLinkConfirmed?item.managerId:null,sourceMessageId,sourceCaseKey:item.caseKey,priority:item.priority.level,note:"Цитата для проверки:\n"+candidate.quote});
  };
  const openCase=(key:string)=>{
    setFilter({...EMPTY_FILTER,status:"all",managerId:"",query:key});setQueryInput(key);setWorkspace("control");
  };
  const tabs = currentData?.summary.tabs ?? {};
  const confirmedTotals = Object.entries(currentData?.summary.confirmedInvoicesByCurrency ?? {});
  const visibleCases=currentData?.cases.slice(page*40,(page+1)*40)??[];
  const selected=visibleCases.find(item=>item.caseKey===selectedKey)??visibleCases[0];

  return <section className="flex h-full min-h-0 flex-col bg-[var(--background)] text-[var(--text)]" aria-label="Контроль счетов и заявок">
    <nav className="flex shrink-0 gap-1 border-b border-[var(--border)] bg-[var(--surface)] px-3 py-1.5" aria-label="Рабочее пространство контроля">
      <button type="button" aria-pressed={workspace==="control"} onClick={()=>setWorkspace("control")} className={`rounded px-3 py-1.5 text-xs ${workspace==="control"?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}>Требует внимания</button>
      <button type="button" aria-pressed={workspace==="tasks"} onClick={()=>{if(workspace!=="tasks"){setTaskSeed(null);setTaskEditorKey(v=>v+1);setWorkspace("tasks");}}} className={`rounded px-3 py-1.5 text-xs ${workspace==="tasks"?"bg-[var(--selected)] font-medium":"hover:bg-[var(--hover)]"}`}>Задачи{taskSummary?.open?` (${taskSummary.open})`:""}{(taskSummary?.reminders??0)>0?<span className="ml-1 text-[var(--warning)]">· {taskSummary?.reminders} напомин.</span>:(taskSummary?.overdue??0)>0?<span className="ml-1 text-[var(--error)]">· {taskSummary?.overdue} проср.</span>:null}</button>
    </nav>
    {workspace==="tasks"?<TasksPanel key={taskEditorKey} seed={taskSeed} initialStatus={initialTaskStatus} navigationState={taskNavigation.current} onNavigationState={value=>{taskNavigation.current=value;navSnapshot.current();}} onOpenMail={onOpenMail} onOpenOrganization={onOpenOrganization} onOpenCase={openCase}/>:<>
    <header className="shrink-0 border-b border-[var(--border)] bg-[var(--surface)] px-3 py-2">
      <div className="flex flex-wrap items-center gap-2">
        <div className="mr-auto flex items-center gap-1"><h1 className="text-sm font-semibold">Коммерческие вопросы {currentData&&<span className="ml-1 font-normal text-[var(--muted)]">{currentData.cases.length}</span>}</h1><HelpHint label="Коммерческие вопросы">Автоматически найденные события, которые стоит проверить. Это не список долгов и не личные задачи.</HelpHint></div>
        <div role="tablist" aria-label="Разделы контроля" className="flex flex-wrap gap-1">
          {TABS.map(tab => <button key={tab.key} type="button" role="tab" aria-selected={filter.tab === tab.key} onClick={() => setFilter(old => ({ ...old, tab: tab.key }))} className={`rounded border px-2 py-1 text-xs ${filter.tab === tab.key ? "border-[var(--accent)] bg-[var(--selected)] font-medium" : "border-[var(--border)] hover:bg-[var(--hover)]"}`}>{tab.label}{tab.key !== "all" && tabs[tab.key] != null ? ` (${tabs[tab.key]})` : ""}</button>)}
        </div>
        <button type="button" title="Сбросить фильтры" onClick={() => { setFilter(EMPTY_FILTER);setQueryInput(""); aiRequestRef.current++; setAiState(null); }} className="ui-button">Сбросить</button>
        <button type="button" disabled={loading} onClick={() => void load(true)} className="rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)] disabled:opacity-50">{loading ? "Загрузка…" : "Обновить"}</button>
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-2 text-xs">
        <select aria-label="Статус" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={filter.status} onChange={e => setFilter(old => ({ ...old, status: e.target.value }))}>
          <option value="active">В работе</option>
          <option value="snoozed">Отложенные</option>
          <option value="done">Обработанные</option>
          <option value="all">Все статусы</option>
        </select>
        <select aria-label="Менеджер" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={filter.managerId} onChange={e => setFilter(old => ({ ...old, managerId: e.target.value }))}>
          <option value={PERSONAL_MANAGERS}>Моя рабочая область</option>
          <option value="">Все менеджеры</option>
          {(data?.filterOptions.managers ?? []).map(manager => <option key={manager.id} value={manager.id}>{manager.name}</option>)}
        </select>
        <form className="flex min-w-40 flex-1 gap-1" onSubmit={e=>{e.preventDefault();setFilter(old=>({...old,query:queryInput.trim()}));}}><input type="search" aria-label="Поиск по контролю" placeholder="Клиент, номер, тема…" className="min-w-0 flex-1 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={queryInput} onChange={e=>setQueryInput(e.target.value)}/><button type="submit" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]">Найти</button></form>
      </div>
      <div className="mt-2"><button type="button" aria-expanded={advanced} onClick={()=>setAdvanced(v=>!v)} className="inline-flex items-center gap-1.5 rounded px-2 py-1 text-xs hover:bg-[var(--hover)]"><SlidersHorizontal size={14}/> Дополнительные фильтры{(filter.organizationId||filter.accountKey||filter.currency||filter.dateFrom||filter.dateTo||filter.sort!=="priority")?" · активны":""}<ChevronDown size={12}/></button></div>
      {advanced&&<div className="mt-2 flex flex-wrap items-center gap-2 text-xs">        <select aria-label="Организация" className="max-w-52 rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={filter.organizationId} onChange={e => setFilter(old => ({ ...old, organizationId: e.target.value }))}>
          <option value="">Все организации</option>
          {(data?.filterOptions.organizations ?? []).map(org => <option key={org.id} value={org.id}>{org.name ?? `ИНН ${org.inn}`}</option>)}
        </select>
        <select aria-label="Аккаунт" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={filter.accountKey} onChange={e => setFilter(old => ({ ...old, accountKey: e.target.value }))}>
          <option value="">Все аккаунты</option>
          {accounts.map(account => { const key = JSON.stringify([account.host, account.port, account.login]); return <option key={key} value={key}>{account.login}</option>; })}
        </select>
        <select aria-label="Валюта" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={filter.currency} onChange={e => setFilter(old => ({ ...old, currency: e.target.value }))}>
          <option value="">Все валюты</option>
          {Array.from(new Set([...(data?.filterOptions.currencies ?? []), "RUB", "USD", "EUR"])).map(code => <option key={code} value={code}>{code}</option>)}
        </select>
        <label className="text-[11px] text-[var(--muted)]">Период с<input type="date" aria-label="Период с" className="ml-1 rounded border border-[var(--border)] bg-[var(--input)] px-1.5 py-1 text-xs" value={filter.dateFrom} onChange={e => setFilter(old => ({ ...old, dateFrom: e.target.value }))} /></label>
        <label className="text-[11px] text-[var(--muted)]">по<input type="date" aria-label="Период по" className="ml-1 rounded border border-[var(--border)] bg-[var(--input)] px-1.5 py-1 text-xs" value={filter.dateTo} onChange={e => setFilter(old => ({ ...old, dateTo: e.target.value }))} /></label>
        <select aria-label="Сортировка" className="rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1" value={filter.sort} onChange={e => setFilter(old => ({ ...old, sort: e.target.value }))}>
          <option value="priority">По приоритету</option>
          <option value="waiting">По возрасту события</option>
          <option value="date">По дате</option>
          <option value="organization">По организации</option>
        </select>
</div>}
      {currentData && <details className="mt-2 text-[11px] text-[var(--muted)]"><summary className="cursor-pointer">Охват анализа и статистика</summary><p className="mt-1">Подсказки по локальной переписке, а не подтверждённые долги.</p><div className="mt-1 flex flex-wrap gap-2">
        <span>В работе: {tabs.all ?? 0} · счетов: {tabs.invoices ?? 0} · заявок: {tabs.requests ?? 0} · открытых вопросов: {tabs.discussions ?? 0}</span>
        {confirmedTotals.map(([code, total]) => <span key={code} className="rounded border border-[var(--border)] px-1.5 py-0.5">Подтверждённые счета ({code}): {money(total)} · не выручка</span>)}
        {currentData.summary.coverage?.invoices && <span>Покрытие базы: счета {currentData.summary.coverage.invoices.includedFacts ?? 0}/{currentData.summary.coverage.invoices.canonicalFacts ?? 0}, коммерческие документы {currentData.summary.coverage.salesFacts?.includedFacts ?? 0}/{currentData.summary.coverage.salesFacts?.canonicalFacts ?? 0}</span>}
      </div></details>}
      {filter.managerId===PERSONAL_MANAGERS&&workManagerIds.length===0&&<p className="mt-1 text-xs text-[var(--muted)]">Выберите свою рабочую область в настройках CRM.</p>}
      {error && <p role="alert" className="mt-2 text-xs text-[var(--error)]">{error}</p>}
    </header>

    <div className="min-h-0 flex-1 overflow-y-auto p-3">
      <div className="mx-auto max-w-6xl space-y-3">
      <p className="text-xs text-[var(--muted)]">Подсказки по переписке. Проверьте вопрос перед обработкой: отсутствие найденного ответа не доказывает, что ответа не было.</p>
      {loading&&<p role="status" className="text-xs text-[var(--muted)]">Обновление вопросов…</p>}
      {!currentData&&!loading&&!error&&<p className="text-xs text-[var(--muted)]">Нет данных контроля.</p>}
      {currentData&&!currentData.cases.length&&!loading&&<div className="rounded-lg border border-[var(--border)] p-4 text-xs"><h3 className="font-medium">В этом срезе нет вопросов</h3><p className="mt-1 text-[var(--muted)]">Проверьте фильтры. Это не подтверждает оплату или завершение всех обсуждений.</p></div>}
      {currentData&&visibleCases.length>0&&<div className="grid items-start gap-3 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.15fr)]">
        <div className="min-w-0 space-y-2">
          <div className="divide-y divide-[var(--border)] overflow-hidden rounded-lg border border-[var(--border)] bg-[var(--surface)]">
            {visibleCases.map(row=><button type="button" key={row.caseKey} aria-pressed={selected?.caseKey===row.caseKey} onClick={()=>setSelectedKey(row.caseKey)} className={`flex w-full min-w-0 items-center gap-2 px-3 py-2 text-left text-xs ${selected?.caseKey===row.caseKey?"bg-[var(--selected)]":"hover:bg-[var(--hover)]"}`}>
              <span className={`h-2 w-2 shrink-0 rounded-full border ${PRIORITY_CLASS[row.priority.level]??""}`} title={PRIORITY_LABEL[row.priority.level]??row.priority.level}/>
              <span className="min-w-0 flex-1"><strong className="block truncate" title={row.title}>{row.title.replace(/ — (связанный ответ не найден|нет наблюдаемой реакции)$/u,"")}</strong><span className="mt-0.5 block truncate text-[11px] text-[var(--muted)]">{row.organizationName??"Клиент не определён"}{row.managerName?" · "+row.managerName:""}</span><span className="mt-0.5 block text-[11px] text-[var(--muted)]">{STATUS_LABEL[row.status]??row.status} · {row.baseDate??"Дата не определена"}{!row.organizationLinkConfirmed?" · проверить связь":""}</span></span><ChevronRight size={14} className="shrink-0 text-[var(--muted)]"/>
            </button>)}
          </div>
          {currentData.cases.length>40&&<div className="flex items-center justify-between text-xs"><button type="button" disabled={page===0} onClick={()=>{setPage(v=>v-1);setSelectedKey(null);}} className="rounded border border-[var(--border)] px-2 py-1 disabled:opacity-40">Назад</button><span className="text-[var(--muted)]">{page*40+1}–{Math.min(currentData.cases.length,(page+1)*40)} / {currentData.cases.length}</span><button type="button" disabled={(page+1)*40>=currentData.cases.length} onClick={()=>{setPage(v=>v+1);setSelectedKey(null);}} className="rounded border border-[var(--border)] px-2 py-1 disabled:opacity-40">Далее</button></div>}
        </div>
        {selected&&[selected].map(item=>{
          const days = snoozeDays[item.caseKey] ?? 7;
          const ai = aiState?.caseKey === item.caseKey ? aiState : null;
          const aiMeta = ai?.data?.result ?? null;
          const aiReport = aiMeta?.report ?? null;
          const next=NEXT_ACTION[item.reasonCode]??{title:"Проверить вопрос",description:item.reason,action:"Открыть письмо"};
          const source=(item.reasonCode==="no_outgoing_response_after_request"||item.reasonCode==="client_followup_without_reply")?(item.primaryMessage??item.latestMessage):(item.latestMessage??item.primaryMessage);
          const isActive=item.status==="active"||item.status==="reopened";

          return <article key={item.caseKey} className="min-w-0 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3">
            <div className="flex flex-wrap items-start gap-2">
              <span className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] font-medium ${PRIORITY_CLASS[item.priority.level] ?? ""}`} title={item.priority.reasons.join("; ")}>{PRIORITY_LABEL[item.priority.level] ?? item.priority.level}</span>
              <div className="min-w-0 flex-1">
                <h2 className="break-words text-sm font-semibold">{item.title.replace(/ — (связанный ответ не найден|нет наблюдаемой реакции)$/u,"")}</h2>
                <p className="mt-0.5 text-xs text-[var(--muted)]">{next.title}</p>
                <p className="mt-0.5 text-[11px] text-[var(--muted)]">
                  {item.organizationName ?? (item.organizationId != null ? `Организация #${item.organizationId}` : "Организация не определена")}{!item.organizationLinkConfirmed?" · связь требует проверки":""}
                  {item.managerName ? ` · менеджер: ${item.managerName}` : " · менеджер не назначен"}
                </p>
              </div>
              <span className={`shrink-0 rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] ${item.reopened ? "text-[var(--warning)]" : "text-[var(--muted)]"}`} title={item.statusReason ?? undefined}>{STATUS_LABEL[item.status] ?? item.status}{item.snoozedUntil && item.status === "snoozed" ? ` до ${dateText(item.snoozedUntil)}` : ""}</span>
              <span className="shrink-0 text-xs text-[var(--muted)]">{item.daysWaiting} дн. с события</span>
            </div>

            <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-[var(--muted)]">
              {item.baseDate&&<span>{item.baseDate}</span>}
              {item.confirmedInvoices.length>0&&<span>Сумма счетов: {Object.entries(item.totalsByCurrency).map(([code,total])=>`${money(total)} ${code}`).join(" · ")} · не оплата</span>}
              {item.dueDate&&<span className={item.dueState==="overdue"?"text-[var(--error)]":""}>Срок: {item.dueDate}</span>}
              {item.note&&<span className="max-w-full truncate" title={item.note}>Заметка: {item.note}</span>}
            </div>
            <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
              {source&&<button type="button" onClick={()=>onOpenMail(source.login,source.header)} className="inline-flex items-center gap-1.5 rounded bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)]"><Mail size={14}/>{next.action}</button>}
              {isActive?<button type="button" disabled={!!busyKey} onClick={()=>void act(item.caseKey,"done")} className="inline-flex items-center gap-1.5 rounded border border-[var(--border)] px-2 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50"><Check size={14}/>Обработано</button>:<button type="button" disabled={!!busyKey} onClick={()=>void act(item.caseKey,"restart")} className="rounded border border-[var(--border)] px-2 py-1.5 text-xs">Вернуть в работу</button>}
              {isActive&&<button type="button" disabled={!!busyKey} onClick={()=>void act(item.caseKey,"snooze",Math.floor(Date.now()/1000)+86400)} className="inline-flex items-center gap-1.5 rounded border border-[var(--border)] px-2 py-1.5 text-xs hover:bg-[var(--hover)]"><Clock size={14}/>На сутки</button>}
              <button type="button" onClick={()=>createTask(item)} className="inline-flex items-center gap-1.5 rounded px-2 py-1.5 text-xs hover:bg-[var(--hover)]"><Plus size={14}/>Задача</button>

            </div>
            <div className="mt-3 border-t border-[var(--border)] pt-2">
            <div className="mb-1 flex items-center gap-1"><h3 className="text-xs font-semibold">Основание</h3><HelpHint label="Основание контроля">{item.noteDisclaimer}</HelpHint></div><p className="text-xs text-[var(--muted)]">{item.reason || next.description}</p>
            <p className="mt-1 text-xs text-[var(--muted)]">{item.organizationInn?`ИНН ${item.organizationInn} · `:""}{LINK_LABEL[item.organizationLinkStatus]??item.organizationLinkStatus}</p>
            <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-[var(--muted)]">
              {item.confirmedInvoices.length > 0 && <span>Подтверждённые счета: {item.confirmedInvoices.map(inv => `${inv.number ?? inv.reference} ${inv.currency} ${money(inv.totalMinor)}`).join("; ")} — не выручка</span>}
              {item.conversation.messageCount > 0 && <span>Сообщений в разговоре: {item.conversation.messageCount}</span>}
              <span>{item.priority.reasons.join(" · ")}</span>
            </div>

            {item.organizationCandidates.length > 0 && <div className="mt-2 rounded border border-[var(--border)] bg-[var(--input)] p-2 text-[11px]">
              <div className="mb-1 font-medium">Неоднозначная связь с организацией — требуется ручное подтверждение</div>
              <div className="space-y-1">{item.organizationCandidates.map(candidate => <div key={candidate.organizationId} className="flex flex-wrap items-center gap-2">
                <span className="min-w-0 flex-1 truncate">{candidate.organizationName ?? `Организация #${candidate.organizationId}`}{candidate.inn ? ` · ИНН ${candidate.inn}` : ""}{candidate.decision ? ` · ${candidate.decision === "confirmed" ? "подтверждена" : "отклонена"}` : ""}</span>
                <button type="button" disabled={busyKey === item.caseKey} onClick={() => void decideLink(item.caseKey, candidate.organizationId, "confirmed")} className="rounded border border-[var(--border)] px-2 py-0.5 hover:bg-[var(--hover)] disabled:opacity-50">Подтвердить</button>
                <button type="button" disabled={busyKey === item.caseKey} onClick={() => void decideLink(item.caseKey, candidate.organizationId, "rejected")} className="rounded border border-[var(--border)] px-2 py-0.5 hover:bg-[var(--hover)] disabled:opacity-50">Отклонить</button>
              </div>)}</div>
            </div>}

            <h3 className="mt-3 mb-1 text-xs font-semibold">Источники</h3><div className="flex flex-wrap items-center gap-1.5">
              {item.primaryMessage && <button type="button" onClick={() => onOpenMail(item.primaryMessage!.login, item.primaryMessage!.header)} className="rounded border border-[var(--border)] px-2 py-1 text-[11px] hover:bg-[var(--hover)]">Письмо</button>}
              {item.conversation.latestMessage && <button type="button" onClick={() => onOpenMail(item.conversation.latestMessage!.login, item.conversation.latestMessage!.header)} className="rounded border border-[var(--border)] px-2 py-1 text-[11px] hover:bg-[var(--hover)]">Последнее письмо</button>}
              {item.documents.map(doc => <button key={`${doc.documentId}-${doc.attachmentId}`} type="button" disabled={!doc.header} onClick={() => { if (doc.header) onOpenDocument(doc.login, doc.header, doc.attachmentId); }} className="max-w-44 truncate rounded border border-[var(--border)] px-2 py-1 text-[11px] hover:bg-[var(--hover)] disabled:opacity-50" title={`Документ: ${doc.filename}`}>Документ: {doc.filename}</button>)}
              {item.organizationId != null && <button type="button" onClick={() => onOpenOrganization(item.organizationId!)} className="rounded border border-[var(--border)] px-2 py-1 text-[11px] hover:bg-[var(--hover)]">Организация</button>}
            </div>
            <details className="mt-3 border-t border-[var(--border)] pt-2" open={!!ai||obligations?.caseKey===item.caseKey}><summary className="cursor-pointer text-xs font-medium">Дополнительные действия</summary><div className="mt-2 flex flex-wrap items-center gap-1.5">
              <button type="button" title="Дополнительный AI-анализ по запросу" disabled={!!busyKey||!!ai?.loading||!!aiState?.loading} onClick={() => void analyze(item.caseKey)} className="rounded border border-[var(--border)] px-2 py-1 text-[11px] hover:bg-[var(--hover)] disabled:opacity-50">{ai?.loading ? "AI-разбор…" : "AI-разбор"}</button>
              <button type="button" disabled={obligations?.loading} onClick={()=>void extractObligations(item.caseKey)} className="rounded border border-[var(--border)] px-2 py-1 text-[11px] hover:bg-[var(--hover)] disabled:opacity-50">AI-обязательства</button>

              {isActive&&<>

              <select aria-label="Срок отложения" className="rounded border border-[var(--border)] bg-[var(--input)] px-1.5 py-1 text-[11px]" value={days} onChange={e => setSnoozeDays(old => ({ ...old, [item.caseKey]: Number(e.target.value) }))}>
                {[3, 7, 14, 30].map(value => <option key={value} value={value}>{value} дн.</option>)}
              </select>
              <button type="button" disabled={busyKey === item.caseKey} onClick={() => void act(item.caseKey, "snooze", Math.floor(Date.now() / 1000) + days * 86400)} className="rounded border border-[var(--border)] px-2 py-1 text-[11px] hover:bg-[var(--hover)] disabled:opacity-50">Отложить</button></>}
            </div></details>


            {obligations?.caseKey===item.caseKey&&<section className="mt-2 space-y-2 rounded border border-[var(--border)] p-2 text-xs">
              <strong>Возможные обязательства · проверьте оригинал письма</strong>
              {obligations.loading&&<p>Анализ последнего исходящего письма…</p>}
              {obligations.error&&<p role="alert" className="text-[var(--error)]">{obligations.error}</p>}
              {obligations.candidates?.length===0&&<p className="text-[var(--muted)]">Явные обязательства не найдены в переданном тексте.</p>}
              {obligations.candidates?.map((candidate,i)=><div key={i} className="space-y-1 border-t border-[var(--border)] pt-2"><p className="font-medium">{candidate.title}</p><p className="whitespace-pre-wrap text-[var(--muted)]">{candidate.quote}</p><button type="button" disabled={!obligations.sourceMessageId} className="rounded border border-[var(--border)] px-2 py-1" onClick={()=>acceptObligation(item,candidate,obligations.sourceMessageId!)}>Проверить и создать задачу</button></div>)}
            </section>}
            {ai && <div className="mt-2 rounded border border-[var(--border)] bg-[var(--input)] p-2 text-[11px]" aria-label="AI-разбор выбранного обсуждения">
              {ai.error && <p role="alert" className="text-[var(--error)]">{ai.error}</p>}
              {ai.loading && <p role="status" className="text-[var(--muted)]">AI анализирует только выбранный кейс и ограниченные сообщения…</p>}
              {aiMeta && aiReport && <div className="space-y-1.5">
                <div className="flex flex-wrap items-center gap-2 text-[10px] text-[var(--muted)]">
                  <span className="font-medium text-[var(--text)]">AI-рекомендация, требуется проверка</span>
                  <span>{aiMeta.provider} · {aiMeta.model}{aiMeta.cached ? " · из кеша" : ""}{aiMeta.paidModelUsed ? " · аналитическая модель" : ""}</span>
                  <span>Предложенный приоритет: {PRIORITY_LABEL[aiReport.suggestedPriority] ?? aiReport.suggestedPriority}</span>
                  <span>Статус не изменяется; письма не отправляются.</span>
                </div>
                {aiReport.summary && <p>{aiReport.summary}</p>}
                <div className="grid grid-cols-1 gap-2 md:grid-cols-3">
                  {([["facts", "Факты"], ["hypotheses", "Гипотезы"], ["recommendations", "Рекомендации"]] as const).map(([key, label]) => <div key={key} className="rounded border border-[var(--border)] p-1.5">
                    <div className="mb-1 font-medium">{label}</div>
                    {(aiReport[key] ?? []).length ? <ul className="list-disc space-y-0.5 pl-4 text-[var(--text-secondary)]">{(aiReport[key] ?? []).map((line, index) => <li key={index}>{line}</li>)}</ul> : <span className="text-[var(--muted)]">—</span>}
                  </div>)}
                </div>
                {aiReport.priorityReason && <p className="text-[var(--muted)]">Обоснование приоритета: {aiReport.priorityReason}</p>}
              </div>}
            </div>}
            </div>
          </article>;
        })}
      </div>}
      </div>
    </div>
    </>}
    {modalTask&&<TaskModal seed={modalTask} onClose={()=>setModalTask(null)} onSaved={()=>setModalTask(null)}/>}
  </section>;
}
