"use client";
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Building2, Contact, GitMerge, ListChecks, Settings2, X, RefreshCw, Plus, Check, Ban, Trash2, Search, ExternalLink, Pencil, Archive, Copy, ChevronLeft, Play, Pause, ScanSearch, AlertTriangle, Paperclip, StickyNote, ShieldCheck } from "lucide-react";
import CounterpartyCheckPanel from "./CounterpartyCheckPanel";
import CustomerProfilePanel from "./CustomerProfilePanel";
import { useDialogs } from "./Dialogs";
import { useMailPages } from "../useMailPages";
import type { Page, InboxCursor } from "../mailPages";
import type { Email, AttachmentInfo } from "./EmailList";
import { managerAvatarColor, managerColorKey } from "./EmailList";
import type { HydratedMail } from "../mailHydration";

type Tab = "orgs" | "contacts" | "review" | "dupes" | "rules";
type OrgSub = "card" | "contacts" | "history" | "docs" | "notes" | "check";
export type CrmState = { tab: Tab; query: string; orgId: number | null; contactId: number | null; orgSub?: OrgSub; contactFromOrg?:number|null; sort?: string; archived?: boolean; groupFilter?: string; incompleteOnly?: boolean };
type Acc = { host: string; port: number; login: string };

type Org = { id: number; inn: string; kpp?: string | null; ogrn?: string | null; name: string | null; shortName?: string | null; city?: string | null; region?: string | null; managerName?: string | null; contactsCount?: number; messagesCount?: number; lastMailAt?: number | null; notesCount?: number; updatedAt?: number; archivedAt?: number | null };
type Contact = { id: number; email: string; name: string | null; firstName?: string | null; lastName?: string | null; middleName?: string | null; position: string | null; phone?: string | null; organizationName?: string | null; lastInteractionAt?: number | null; updatedAt?: number; archivedAt?: number | null };
type Proposal = { id: number; kind: string; email?: string | null; name?: string | null; firstName?: string | null; lastName?: string | null; middleName?: string | null; inn: string; kpp: string; ogrn?: string | null; company?: string | null; position?: string | null; phone?: string | null; region?: string | null; city?: string | null; address?: string | null; website?: string | null; domain?: string | null; confidence: number; samples: number; source: string; status: string; message_id?: string | null; local_id?: number | null };
type ReviewItem = { id: number; kind: string; email?: string | null; inn?: string | null; kpp?: string | null; organizationId?: number | null; organizationName?: string | null; contactId?: number | null; contactName?: string | null; confidence: number; status: string; payload?: Record<string, unknown>; createdAt?: number; message_id?: string | null; local_id?: number | null; source?: string };
type DuplicateEntity = { id: number; title: string; subtitle: string; inn?: string | null; kpp?: string | null; ogrn?: string | null; email?: string | null; phones?: string[]; city?: string | null; region?: string | null };
type DuplicatePair = { kind: string; score: number; reasons: string[]; left: DuplicateEntity; right: DuplicateEntity };
type MergeConflict = { field: string; label: string; sourceValue: string | null; targetValue: string | null };
type MergePreview = { kind: string; source: Record<string, unknown>; target: Record<string, unknown>; conflicts: MergeConflict[]; links: Record<string, number>; warnings: string[] };
type Status = { totalMessages: number; totalLocal: number; availableMessages: number; availableLocal: number; pendingMessages: number; pendingLocal: number; doneMessages: number; doneLocal: number; failedMessages: number; failedLocal: number; pendingProposalsContacts: number; pendingProposalsOrganizations: number; pendingReview: number; paused: boolean; algorithmVersion: number };
type Manager = { id: number; name: string; email: string | null; phone: string | null; note: string; active: boolean };
type Rule = { id: number; name: string; enabled: boolean; priority: number; kind: string; organizationId: number | null; region: string | null; federalDistrict: string | null; city: string | null; managerId: number; managerName: string; autoMove: boolean; targetFolder: string | null; autoMoveBaselineId: number };
type RuleInput = { id?: number | null; name: string; enabled?: boolean; priority?: number; kind: string; organizationId?: number | null; region?: string | null; federalDistrict?: string | null; city?: string | null; managerId: number; autoMove?: boolean; targetFolder?: string | null };
type RulePreview = { rule: Rule | null; items: { organizationId: number; organizationName: string; region: string | null; city: string | null; managerName: string | null; messages: number; newMessages: number; targetFolder: string | null; autoMove: boolean }[]; totalMessages: number; totalNewMessages: number; wouldMove: number };
type Note = { id: number; entityType: string; entityId: number; body: string; createdAt: number; updatedAt: number };
type CrmPhone = { id: number; phone: string; normalized: string; ext: string | null; label: string };
type Branch = { id: number; organizationId: number; kpp: string | null; name: string | null; address: string | null; region: string | null; city: string | null; source: string };
type OrgRef = { id: number; inn: string; name: string | null };
type OrgDetail = { id: number; inn: string; kpp: string | null; ogrn: string | null; name: string | null; shortName: string | null; legalAddress: string | null; actualAddress: string | null; region: string | null; city: string | null; federalDistrict: string | null; website: string | null; serviceRegion: string | null; notes: string | null; source: string; dataUpdatedAt: number | null; createdAt: number; updatedAt: number; archivedAt: number | null; excludedFromAssignment: boolean; manager: Manager | null; phones: CrmPhone[]; emails: string[]; domains: string[]; branches: Branch[]; contacts: Contact[]; noteItems: Note[] };
type ContactDetail = { id: number; email: string; name: string | null; firstName: string | null; lastName: string | null; middleName: string | null; position: string | null; department: string | null; notes: string | null; source: string; createdAt: number; updatedAt: number; archivedAt: number | null; emails: { email: string; isPrimary: boolean }[]; phones: CrmPhone[]; organizations: OrgRef[]; noteItems: Note[] };
type DadataSuggestion = { name: string | null; shortName: string | null; fullName: string | null; inn: string | null; kpp: string | null; ogrn: string | null; address: string | null; region: string | null; city: string | null; federalDistrict: string | null; website: string | null };
type DadataResult = { suggestions: DadataSuggestion[]; cached: boolean };
type OrgInput = { inn: string; name?: string | null; shortName?: string | null; kpp?: string | null; ogrn?: string | null; legalAddress?: string | null; actualAddress?: string | null; region?: string | null; city?: string | null; federalDistrict?: string | null; website?: string | null; serviceRegion?: string | null; notes?: string | null; managerId?: number | null; phones?: string[]; emails?: string[]; domains?: string[] };
type ContactInput = { emails?: string[]; phones?: string[]; firstName?: string | null; lastName?: string | null; middleName?: string | null; name?: string | null; position?: string | null; department?: string | null; notes?: string | null; organizationIds?: number[] | null };

const fld = "h-8 rounded border border-[var(--border)] bg-[var(--input)] px-2 text-xs text-[var(--text)]";
const area = "w-full rounded border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-xs text-[var(--text)]";
const btn = "ui-button";
const primary = "ui-primary";
const fmtTime = (v?: number | null) => v ? new Date(v * 1000).toLocaleString("ru-RU", { day: "2-digit", month: "2-digit", year: "numeric", hour: "2-digit", minute: "2-digit" }) : "";
const cleanLines = (s: string) => s.split(/\r?\n/).map(v => v.trim()).filter(Boolean);

const ORG_FORM_PREFIXES: [RegExp, string][] = [
  [/^общество с ограниченной ответственностью\s+/i, "ООО "],
  [/^публичное акционерное общество\s+/i, "ПАО "],
  [/^непубличное акционерное общество\s+/i, "АО "],
  [/^закрытое акционерное общество\s+/i, "ЗАО "],
  [/^открытое акционерное общество\s+/i, "ОАО "],
  [/^акционерное общество\s+/i, "АО "],
  [/^индивидуальный предприниматель\s+/i, "ИП "],
];
function shortOrgName(o: { shortName?: string | null; name?: string | null }): string {
  const short = o.shortName?.trim();
  if (short) return short;
  const full = o.name?.trim();
  if (!full) return "Без названия";
  for (const [pattern, replacement] of ORG_FORM_PREFIXES) {
    if (pattern.test(full)) return full.replace(pattern, replacement);
  }
  return full;
}
function regionLabel(city?: string | null, region?: string | null): string {
  const c = city?.trim() || "";
  const r = region?.trim() || "";
  if (!r) return c;
  if (!c) return r;
  return r.toLowerCase().includes(c.toLowerCase()) ? r : `${r}, ${c}`;
}
const CONTACT_GROUPS = [["", "Все организации"], ["Шевченко", "Шевченко"], ["Лиля и Света", "Лиля и Света"], ["Олеся", "Олеся"], ["Общие", "Общие"], ["none", "Без менеджера"]] as const;
const ORG_SORTS = [["name","По названию"],["inn","По ИНН"],["region","По региону"],["contacts","По контактам"],["messages","По письмам"],["activity","По последней переписке"],["updated","По изменению"]] as const;
const CONTACT_SORTS = [["name","По имени"],["updated","По изменению"],["interaction","По активности"],["messages","По письмам"]] as const;
const fmtOrgDate = (v?:number|null) => v && v>0 ? new Date(v*1000).toLocaleDateString("ru-RU") : "—";
const orgMissing = (o:Org) => [!o.name?.trim()&&!o.shortName?.trim()?"Название":null,!o.region?.trim()?"Регион":null,!o.managerName?"Ответственный":null].filter(Boolean).join(", ");
function OrgIndicators({org}:{org:Org}) {const missing=orgMissing(org);return <span className="inline-flex shrink-0 items-center gap-1.5">{Boolean(org.notesCount)&&<span className="inline-flex items-center gap-0.5 text-[var(--accent)]" title={`Заметок: ${org.notesCount}`}><StickyNote size={12}/><span className="tabular-nums text-[10px]">{org.notesCount}</span></span>}{missing&&<span className="text-[var(--warning)]" title={`Не заполнено: ${missing}`} aria-label={`Не заполнено: ${missing}`}><AlertTriangle size={13}/></span>}</span>;}

function OrgManager({name,colors}:{name?:string|null;colors:Record<string,string>}) {
  return <span className="inline-flex max-w-full items-center gap-1.5" title={name || "Ответственный не назначен"}>
    <span aria-hidden="true" className="h-2 w-2 shrink-0 rounded-full" style={{backgroundColor:managerAvatarColor(name||undefined,colors)}}/>
    <span className={`truncate ${name?"":"text-[var(--muted)]"}`}>{name||"Не назначен"}</span>
  </span>;
}
function OrgList({items,total,loading,selected,onSelect,onMore,hasMore,sort,onSort,colors}:{
  items:Org[];total:number;loading:boolean;selected:number|null;onSelect:(id:number)=>void;onMore:()=>void;hasMore:boolean;sort:string;onSort:(s:string)=>void;colors:Record<string,string>
}) {
  const compact=selected!==null;
  const columns=[["name","Организация"],["inn","ИНН"],["region","Регион / город"],["manager","Ответственный"],["contacts","Контакты"],["messages","Письма"],["activity","Последнее письмо"]] as const;
  const open=(o:Org)=>onSelect(o.id);
  return <div className={`${compact?"flex w-[min(300px,38%)] min-w-[180px] max-w-[55%] resize-x shrink-0 flex-col border-r border-[var(--border)]":"flex min-w-0 flex-1 flex-col"} min-h-0 text-xs`}>
    <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--border)] px-3 py-2 text-[11px] text-[var(--muted)]">
      <span>Организаций: <strong className="font-medium tabular-nums text-[var(--text)]">{total.toLocaleString("ru-RU")}</strong> · показано {items.length.toLocaleString("ru-RU")}</span>
      {loading&&<span role="status">Загрузка…</span>}
    </div>
    <div className="min-h-0 flex-1 overflow-auto">
      {compact?<div className="divide-y divide-[var(--border)]">
        {items.map(o=><button type="button" key={o.id} aria-pressed={selected===o.id} onClick={()=>open(o)} className={`block w-full min-w-0 border-l-2 px-2.5 py-2 text-left hover:bg-[var(--hover)] ${selected===o.id?"border-l-[var(--accent)] bg-[var(--selected)]":"border-l-transparent"}`}>
          <span className="flex items-center gap-2"><span className="min-w-0 flex-1 truncate font-medium" title={o.name||o.shortName||o.inn}>{shortOrgName(o)}</span><OrgIndicators org={o}/></span>
          <span className="mt-1 flex items-center justify-between gap-2 text-[11px] text-[var(--muted)]"><span className="truncate tabular-nums">{o.inn||"ИНН не указан"}</span><span className="shrink-0 tabular-nums" title="Контакты / письма">{o.contactsCount??"—"} конт. · {o.messagesCount??"—"} пис.</span></span>
          <span className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px]"><OrgManager name={o.managerName} colors={colors}/><span className="truncate text-[var(--muted)]">{regionLabel(o.city,o.region)||"Регион не указан"}</span></span>
        </button>)}
      </div>:<table aria-label="Список организаций" className="w-full min-w-[820px] table-fixed border-separate border-spacing-0 text-left">
        <colgroup><col style={{width:"28%"}}/><col style={{width:"12%"}}/><col style={{width:"19%"}}/><col style={{width:"15%"}}/><col style={{width:"8%"}}/><col style={{width:"8%"}}/><col style={{width:"10%"}}/></colgroup>
        <thead className="sticky top-0 z-10 bg-[var(--surface)] text-[11px] text-[var(--muted)]"><tr>{columns.map(([key,label])=><th key={key} scope="col" aria-sort={sort===key?(["contacts","messages","activity"].includes(key)?"descending":"ascending"):undefined} className={`border-b border-[var(--border)] px-2.5 py-2 font-medium ${["contacts","messages"].includes(key)?"text-right":""}`}>
          {key==="manager"?label:<button type="button" onClick={()=>onSort(key)} className="inline-flex max-w-full items-center gap-1 text-left hover:text-[var(--text)]" title={`Сортировать: ${label}`}>{label}{sort===key&&<span aria-hidden="true" className="text-[var(--accent)]">{["contacts","messages","activity"].includes(key)?"↓":"↑"}</span>}</button>}
        </th>)}</tr></thead>
        <tbody>{items.map(o=><tr key={o.id} onClick={()=>open(o)} className="cursor-pointer hover:bg-[var(--hover)] [&>td]:border-b [&>td]:border-[var(--border)]">
          <td className="px-2.5 py-2"><button type="button" onClick={e=>{e.stopPropagation();open(o);}} className="block w-full min-w-0 text-left" title={o.name||o.shortName||o.inn}>
            <span className="flex items-center gap-2"><span className={`min-w-0 flex-1 truncate font-medium ${!o.name?.trim()&&!o.shortName?.trim()?"text-[var(--muted)]":""}`}>{shortOrgName(o)}</span><OrgIndicators org={o}/></span>
            {o.archivedAt&&<span className="text-[10px] text-[var(--muted)]">Архив</span>}
          </button></td>
          <td className="px-2.5 py-2"><span className="block truncate tabular-nums" title={o.inn}>{o.inn||"—"}</span></td>
          <td className="px-2.5 py-2"><span className="block truncate" title={o.region||o.city||""}>{o.region||o.city||"—"}</span>{o.city&&o.region&&o.city.trim().toLowerCase()!==o.region.trim().toLowerCase()&&<span className="block truncate text-[11px] text-[var(--muted)]" title={o.city}>{o.city}</span>}</td>
          <td className="px-2.5 py-2"><OrgManager name={o.managerName} colors={colors}/></td>
          <td className="px-2.5 py-2 text-right tabular-nums"><span className={o.contactsCount?"":"text-[var(--muted)]"}>{o.contactsCount??"—"}</span></td>
          <td className="px-2.5 py-2 text-right tabular-nums"><span className={o.messagesCount?"":"text-[var(--muted)]"}>{o.messagesCount??"—"}</span></td>
          <td className="px-2.5 py-2 whitespace-nowrap tabular-nums text-[var(--muted)]">{fmtOrgDate(o.lastMailAt)}</td>
        </tr>)}</tbody>
      </table>}
      {!items.length&&!loading&&<p className="p-6 text-center text-[var(--muted)]">Организации не найдены</p>}
      {hasMore&&<button type="button" className="w-full border-t border-[var(--border)] p-2 text-xs text-[var(--accent)] hover:bg-[var(--hover)] disabled:opacity-40" disabled={loading} onClick={onMore}>Загрузить ещё</button>}
    </div>
  </div>;
}

function ErrorLine({ error }: { error: string }) {
  return error ? <p role="alert" className="border-b border-[var(--border)] px-3 py-1.5 text-xs text-[var(--error)]">{error}</p> : null;
}

function CopyBtn({ value, label }: { value: string; label: string }) {
  const dialogs = useDialogs();
  if (!value) return null;
  return <button type="button" title={`Копировать ${label}`} aria-label={`Копировать ${label}`} className="rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={async () => { try { await navigator.clipboard.writeText(value); dialogs.notify("Скопировано", "success", { duration: 1400 }); } catch (e) { dialogs.notify(String(e), "error"); } }}><Copy size={12} /></button>;
}

function NotesBox({ entityType, entityId, notes, onChange, error }: { entityType: "organization" | "contact"; entityId: number; notes: Note[]; onChange: () => void; error?: (s: string) => void }) {
  const dialogs = useDialogs();
  const [body, setBody] = useState("");
  const [editing, setEditing] = useState<number | null>(null);
  const [editBody, setEditBody] = useState("");
  const [busy, setBusy] = useState(false);
  async function add() {
    if (!body.trim()) return;
    setBusy(true);
    try { await invoke("crm_add_note", { entityType, entityId, body: body.trim() }); setBody(""); onChange(); }
    catch (e) { error?.(String(e)); await dialogs.alert({ title: "Не удалось добавить заметку", message: String(e), tone: "error" }); }
    finally { setBusy(false); }
  }
  async function saveEdit(id: number) {
    try { await invoke("crm_update_note", { id, body: editBody.trim() }); setEditing(null); onChange(); } catch (e) { error?.(String(e)); }
  }
  async function remove(id: number) {
    if (!await dialogs.confirm({ title: "Удалить заметку?", message: "Заметка будет удалена без возможности восстановления.", confirmLabel: "Удалить", danger: true })) return;
    try { await invoke("crm_delete_note", { id }); onChange(); } catch (e) { error?.(String(e)); }
  }
  return <div className="space-y-2">
    {notes.map(n => <div key={n.id} className="rounded border border-[var(--border)] p-2">
      {editing === n.id ? <><textarea aria-label="Текст заметки" rows={2} className={area} value={editBody} onChange={e => setEditBody(e.target.value)} /><div className="mt-1 flex gap-1"><button type="button" className={btn} onClick={() => void saveEdit(n.id)}>Сохранить</button><button type="button" className={btn} onClick={() => setEditing(null)}>Отмена</button></div></> : <>
        <p className="whitespace-pre-wrap break-words">{n.body}</p>
        <div className="mt-1 flex items-center gap-1 text-[10px] text-[var(--muted)]"><span>{fmtTime(n.createdAt)}{n.updatedAt > n.createdAt ? ` · изм. ${fmtTime(n.updatedAt)}` : ""}</span><button type="button" title="Редактировать заметку" aria-label="Редактировать заметку" className="ml-auto rounded p-1 hover:bg-[var(--hover)]" onClick={() => { setEditing(n.id); setEditBody(n.body); }}><Pencil size={11} /></button><button type="button" title="Удалить заметку" aria-label="Удалить заметку" className="rounded p-1 text-[var(--error)] hover:bg-[var(--hover)]" onClick={() => void remove(n.id)}><Trash2 size={11} /></button></div>
      </>}
    </div>)}
    <div className="flex gap-1"><input aria-label="Новая заметка" placeholder="Добавить заметку…" className={`${fld} min-w-0 flex-1`} value={body} onChange={e => setBody(e.target.value)} onKeyDown={e => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void add(); } }} /><button type="button" title="Добавить заметку" aria-label="Добавить заметку" disabled={busy || !body.trim()} className={primary} onClick={() => void add()}><Plus size={13} /></button></div>
  </div>;
}

function HistoryBox({ kind, id, accounts, convert, onSelectEmail }: { kind: "organization" | "contact"; id: number; accounts: Acc[]; convert: (header: unknown, login: string) => Email; onSelectEmail?: (email: Email) => void }) {
  type Entry = { login: string; header: unknown };
  const pages = useMailPages<Entry, InboxCursor>(JSON.stringify([kind, id, accounts]), cursor => invoke<Page<Entry, InboxCursor>>(kind === "organization" ? "crm_organization_history_page" : "crm_contact_history_page", kind === "organization" ? { accounts, organizationId: id, cursor, limit: 50 } : { accounts, contactId: id, cursor, limit: 50 }), e => JSON.stringify([e.login, (e.header as { folder?: string; validity?: number; uid?: number }).folder, (e.header as { validity?: number }).validity, (e.header as { uid?: number }).uid]));
  return <div>
    {pages.items.map((entry, i) => {
      const e = convert(entry.header, entry.login);
      return <button type="button" key={i} onClick={() => onSelectEmail?.(e)} className="block w-full border-b border-[var(--border)] px-3 py-2 text-left hover:bg-[var(--hover)]">
        <span className="flex items-center gap-2 text-[11px] text-[var(--muted)]"><span className="shrink-0">{e.address?accounts.some(a=>a.login.toLowerCase()===e.address.toLowerCase())?"↗ Исходящее":"↘ Входящее":"Направление неизвестно"}</span><span>{e.date}</span><span className="truncate">{e.sender}</span></span>
        <span className="mt-0.5 block truncate text-xs font-medium">{e.subject || "(без темы)"}</span>
        {e.preview && <span className="mt-0.5 line-clamp-1 block text-[11px] text-[var(--muted)]">{e.preview}</span>}
      </button>;
    })}
    {pages.error && <p role="alert" className="p-3 text-xs text-[var(--error)]">Не удалось загрузить историю: {pages.error}</p>}
    {pages.loading && <p role="status" className="p-3 text-xs text-[var(--muted)]">Загрузка…</p>}
    {!pages.loading && !pages.error && !pages.items.length && <p className="p-3 text-xs text-[var(--muted)]">Связанных писем в локальном архиве пока нет.</p>}
    {pages.hasMore && !pages.loading && <button type="button" className="w-full p-2 text-xs text-[var(--accent)] hover:bg-[var(--hover)]" onClick={() => void pages.loadMore()}>Загрузить ещё</button>}
  </div>;
}

function DaDataBox({ org, onApplied, onError }: { org: OrgDetail; onApplied: (d: OrgDetail) => void; onError: (s: string) => void }) {
  const dialogs = useDialogs();
  const [query, setQuery] = useState(org.inn || org.name || "");
  const [suggestions, setSuggestions] = useState<DadataSuggestion[]>([]);
  const [cached, setCached] = useState(false);
  const [selected, setSelected] = useState<DadataSuggestion | null>(null);
  const [fields, setFields] = useState<string[]>(["name", "kpp", "legalAddress", "region"]);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState("");
  const fieldLabels: [string, keyof DadataSuggestion][] = [["Краткое название", "shortName"], ["Полное наименование", "name"], ["КПП", "kpp"], ["Юридический адрес", "address"], ["Регион", "region"]];
  const fieldKey: Record<string, keyof DadataSuggestion> = { name: "name", kpp: "kpp", legalAddress: "address", region: "region" };
  async function search() {
    if (query.trim().length < 2) return;
    setBusy(true); setMsg(""); setSuggestions([]); setSelected(null);
    try {
      const res = await invoke<DadataResult>("crm_dadata_suggest", { query: query.trim(), mode: null });
      setSuggestions(res.suggestions); setCached(res.cached);
      if (res.suggestions.length === 1) setSelected(res.suggestions[0]);
      if (!res.suggestions.length) setMsg("DaData не нашёл организацию по запросу.");
    } catch (e) { const s = String(e); setMsg(s); onError(s); }
    finally { setBusy(false); }
  }
  async function apply(overwrite = false) {
    if (!selected || !fields.length) return;
    setBusy(true); setMsg("");
    try {
      const detail = await invoke<OrgDetail>("crm_dadata_apply", { organizationId: org.id, suggestion: selected, fields, overwriteManual: overwrite });
      onApplied(detail); setMsg("Данные DaData применены к выбранным полям.");
    } catch (e) {
      const s = String(e);
      if (!overwrite && s.includes("вручную")) {
        const ok = await dialogs.confirm({ title: "Перезаписать поля, изменённые вручную?", message: s + "\n\nПродолжить и перезаписать только выбранные вами поля?", confirmLabel: "Перезаписать", danger: true });
        if (ok) { await apply(true); return; }
      }
      setMsg(s);
    } finally { setBusy(false); }
  }
  return <div className="rounded border border-[var(--border)] p-2">
    <div className="mb-1 flex items-center gap-1 text-[11px] font-medium text-[var(--text-secondary)]"><ScanSearch size={13} />Поиск и заполнение DaData</div>
    <div className="flex flex-wrap gap-1">
      <input aria-label="Запрос DaData" placeholder="ИНН или название" className={`${fld} min-w-40 flex-1`} value={query} onChange={e => setQuery(e.target.value)} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); void search(); } }} />
      <button type="button" className={btn} disabled={busy || query.trim().length < 2} onClick={() => void search()}>Найти</button>
    </div>
    {msg && <p role="status" className="mt-1 text-[11px] text-[var(--muted)]">{msg}</p>}
    {suggestions.length > 0 && <div className="mt-1 max-h-40 space-y-1 overflow-y-auto">
      {suggestions.map((s, i) => <button type="button" key={i} onClick={() => setSelected(s)} className={`block w-full rounded border px-2 py-1.5 text-left ${selected === s ? "border-[var(--accent)] bg-[var(--selected)]" : "border-[var(--border)] hover:bg-[var(--hover)]"}`}>
        <span className="block truncate text-xs font-medium">{s.shortName || s.name || s.inn}</span>
        <span className="block truncate text-[10px] text-[var(--muted)]">ИНН {s.inn || "—"}{s.kpp ? ` · КПП ${s.kpp}` : ""}{s.city ? ` · ${s.city}` : ""}</span>
      </button>)}
    </div>}
    {cached && <p className="mt-1 text-[10px] text-[var(--muted)]">Ответ из локального кэша DaData</p>}
    {selected && <div className="mt-2 space-y-1">
      <div className="text-[11px] text-[var(--muted)]">Выберите поля для заполнения из выбранного ответа:</div>
      <div className="grid grid-cols-1 gap-1 sm:grid-cols-2">{fieldLabels.map(([label, key]) => {
        const fieldName = Object.entries(fieldKey).find(([, k]) => k === key)?.[0] ?? key;
        const value = selected[key];
        return <label key={fieldName} className="flex items-start gap-1.5 text-[11px]"><input type="checkbox" checked={fields.includes(fieldName)} disabled={!value} onChange={e => setFields(old => e.target.checked ? [...old, fieldName] : old.filter(x => x !== fieldName))} /><span className="min-w-0"><span className="text-[var(--muted)]">{label}: </span><span className="break-words">{value ? String(value) : "—"}</span></span></label>;
      })}</div>
      <button type="button" className={primary} disabled={busy || !fields.length || !selected.inn} onClick={() => void apply(false)}>Применить выбранные поля</button>
      {!selected.inn && <p className="text-[11px] text-[var(--warning)]">В ответе нет ИНН — применять к карточке небезопасно.</p>}
    </div>}
  </div>;
}

function OrgDocumentsBox({id,accounts,convert,onSelectEmail,onOpenMail,onOpenDocument}:{id:number;accounts:Acc[];convert:(header:unknown,login:string)=>Email;onSelectEmail?:(email:Email)=>void;onOpenMail?:(login:string,header:unknown)=>void;onOpenDocument?:(login:string,header:unknown,attachmentId:number)=>void}){
  type Entry={login:string;header:unknown};
  type Location={login:string;folder:string;validity:number;uid:number};
  type FileEntry=Location&{files:AttachmentInfo[]};
  const pages=useMailPages<Entry,InboxCursor>(JSON.stringify(["org-docs",id,accounts]),cursor=>invoke<Page<Entry,InboxCursor>>("crm_organization_history_page",{accounts,organizationId:id,cursor,limit:50}),e=>JSON.stringify([e.login,(e.header as {folder?:string}).folder,(e.header as {validity?:number}).validity,(e.header as {uid?:number}).uid]));
  const location=(e:Entry):Location=>{const h=e.header as {folder:string;validity:number;uid:number};return {login:e.login,folder:h.folder,validity:h.validity,uid:h.uid};};
  const keyOf=(e:Location)=>JSON.stringify([e.login,e.folder,e.validity,e.uid]);
  const scope=JSON.stringify([id,accounts]);
  const locationKey=JSON.stringify(pages.items.map(location));
  const cache=useRef<{scope:string;entries:Record<string,FileEntry>}>({scope:"",entries:{}});
  const [indexed,setIndexed]=useState<{scope:string;entries:Record<string,FileEntry>}>({scope:"",entries:{}});
  const [loading,setLoading]=useState(false);
  const [err,setErr]=useState("");
  const [revision,setRevision]=useState(0);
  const [query,setQuery]=useState("");
  useEffect(()=>{
    if(cache.current.scope!==scope)cache.current={scope,entries:{}};
    const [,accountList]=JSON.parse(scope) as [number,Acc[]];
    let active=true;
    const missing=(JSON.parse(locationKey) as Location[]).filter(e=>!Object.prototype.hasOwnProperty.call(cache.current.entries,keyOf(e)));
    setErr("");setLoading(missing.length>0);
    const load=async()=>{
      try{
        for(let i=0;i<missing.length;i+=100){
          const entries=await invoke<FileEntry[]>("contact_history_attachments",{accounts:accountList,locations:missing.slice(i,i+100)});
          if(!active)return;
          for(const e of entries)cache.current.entries[keyOf(e)]=e;
          setIndexed({scope,entries:{...cache.current.entries}});
        }
      }catch(e){if(active)setErr(String(e));}
      finally{if(active)setLoading(false);}
    };
    void load();return()=>{active=false;};
  },[locationKey,scope,revision]);
  const files=pages.items.flatMap(entry=>{
    const loc=location(entry);
    const indexedEntry=indexed.scope===scope?indexed.entries[keyOf(loc)]:undefined;
    return (indexedEntry?.files??[]).map(file=>({entry,file,key:keyOf(loc)+":"+String(file.id??file.section??file.filename)}));
  });
  const normalized=query.trim().toLocaleLowerCase("ru");
  const filtered=files.filter(({entry,file})=>!normalized||[file.filename,convert(entry.header,entry.login).subject].some(v=>v.toLocaleLowerCase("ru").includes(normalized)));
  const openMail=(entry:Entry)=>onOpenMail?onOpenMail(entry.login,entry.header):onSelectEmail?.(convert(entry.header,entry.login));
  return <div className="min-w-0">
    <div className="mb-2 flex items-center gap-2"><input aria-label="Поиск документа" className={fld+" min-w-0 flex-1"} placeholder="Название файла или тема письма" value={query} onChange={e=>setQuery(e.target.value)}/><button type="button" className={btn} title="Обновить индекс вложений" aria-label="Обновить индекс вложений" disabled={loading} onClick={()=>{cache.current={scope,entries:{}};setRevision(v=>v+1);}}><RefreshCw size={14}/></button></div>
    <p className="mb-2 text-[11px] text-[var(--muted)]">Документы: {filtered.length} · по загруженной истории</p>
    {filtered.map(({entry,file,key})=><div key={key} className="flex items-center gap-2 border-b border-[var(--border)] py-2"><Paperclip size={14} className="shrink-0 text-[var(--muted)]"/><button type="button" title={file.filename} className="min-w-0 flex-1 text-left hover:underline" onClick={()=>file.id!=null&&onOpenDocument?onOpenDocument(entry.login,entry.header,file.id):openMail(entry)}><span className="block truncate font-medium">{file.filename}</span><span className="block truncate text-[11px] text-[var(--muted)]">{convert(entry.header,entry.login).subject||"Без темы"}</span></button><button type="button" className={btn} onClick={()=>openMail(entry)}>Письмо</button></div>)}
    {loading&&<p role="status" className="p-3 text-xs text-[var(--muted)]">Загрузка вложений…</p>}
    {err&&<p role="alert" className="p-3 text-xs text-[var(--error)]">Ошибка загрузки вложений: {err}</p>}
    {pages.error&&<p role="alert" className="p-3 text-xs text-[var(--error)]">Не удалось загрузить историю: {pages.error}</p>}
    {!loading&&!err&&!pages.loading&&!pages.error&&!filtered.length&&<p className="p-3 text-xs text-[var(--muted)]">{files.length?"Нет документов по запросу.":"В загруженной части истории нет вложений."}</p>}
    {pages.hasMore&&!pages.loading&&<button type="button" disabled={loading} className="w-full p-2 text-xs text-[var(--accent)] hover:bg-[var(--hover)]" onClick={()=>void pages.loadMore()}>Загрузить ещё</button>}
  </div>;
}

function OrganizationTasks({id,onCreateTask,onOpenControl}:{id:number;onCreateTask?:()=>void;onOpenControl?:(key?:string)=>void}){
  const [data,setData]=useState<{total:number;rows:{id:number;title:string;status:string;dueAt:number|null;overdue:boolean;sourceCaseKey:string|null;managerName:string|null}[]}|null>(null);
  const [error,setError]=useState("");
  useEffect(()=>{
    let active=true;setData(null);setError("");
    const load=()=>void invoke<NonNullable<typeof data>>("tasks_list",{filter:{organizationId:id,status:"open",limit:10}}).then(v=>{if(active)setData(v);}).catch(e=>{if(active)setError(String(e));});
    load();window.addEventListener("barabachka-tasks-changed",load);
    return()=>{active=false;window.removeEventListener("barabachka-tasks-changed",load);};
  },[id]);
  if(data?.total===0&&!error)return null;
  return <section className="space-y-2 border-b border-[var(--border)] pb-3" aria-label="Задачи организации">
    <div className="flex items-center justify-between gap-2"><h2 className="text-sm font-semibold">Активные задачи {data? "("+data.total+")":""}</h2>{onCreateTask&&<button type="button" className={btn} onClick={onCreateTask}>+ Задача</button>}</div>
    {error&&<p role="alert" className="text-[var(--error)]">{error}</p>}
    {!data&&!error&&<p className="text-[var(--muted)]">Загрузка…</p>}
    {data?.rows.map(t=><div key={t.id} className="flex items-start gap-2 border-t border-[var(--border)] pt-1.5"><div className="min-w-0 flex-1"><div className="break-words font-medium">{t.title}</div><div className={t.overdue?"text-[var(--error)]":"text-[var(--muted)]"}>{t.dueAt?new Date(t.dueAt*1000).toLocaleString("ru-RU"):"Без срока"} · {t.managerName??"Не назначен"}</div></div>{t.sourceCaseKey&&onOpenControl&&<button type="button" className={btn} onClick={()=>onOpenControl(t.sourceCaseKey!)}>Вопрос</button>}</div>)}
    {data?.total===0&&<p className="text-[var(--muted)]">Нет активных задач</p>}
    {data&&data.total>data.rows.length&&<p className="text-[var(--muted)]">Первые {data.rows.length} из {data.total}. Полный список в разделе задач.</p>}
  </section>;
}

function OrgDetailPanel({ id, sub, setSub, managers, accounts, convert, onBack, onOpenContact, onSelectEmail, onOpenMail, onOpenDocument, onOpenControl, onCreateTask, onChanged, onError }: { id: number; sub:OrgSub; setSub:(sub:OrgSub)=>void; managers: Manager[]; accounts: Acc[]; convert: (header: unknown, login: string) => Email; onBack: () => void; onOpenContact: (id: number) => void; onSelectEmail?: (e: Email) => void; onOpenMail?: (login: string, header: unknown) => void; onOpenDocument?: (login: string, header: unknown, attachmentId: number) => void; onOpenControl?: (caseKey?: string) => void; onCreateTask?: (seed: import("./TasksPanel").TaskSeed) => void; onChanged: () => void; onError: (s: string) => void }) {
  const dialogs = useDialogs();
  const [detail, setDetail] = useState<OrgDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [editing, setEditing] = useState(false);
  const [form, setForm] = useState<OrgInput>({ inn: "" });
  const [phonesText, setPhonesText] = useState("");
  const [emailsText, setEmailsText] = useState("");
  const [domainsText, setDomainsText] = useState("");
  const [saving, setSaving] = useState(false);
  const load = useCallback(async () => {
    setLoading(true);
    try {
      const d = await invoke<OrgDetail>("crm_organization_detail", { id });
      setDetail(d);
      setForm({ inn: d.inn, name: d.name, shortName: d.shortName, kpp: d.kpp, ogrn: d.ogrn, legalAddress: d.legalAddress, actualAddress: d.actualAddress, region: d.region, city: d.city, federalDistrict: d.federalDistrict, website: d.website, serviceRegion: d.serviceRegion, notes: d.notes, managerId: d.manager?.id ?? null });
      setPhonesText(d.phones.map(p => p.phone).join("\n")); setEmailsText(d.emails.join("\n")); setDomainsText(d.domains.join("\n"));
    } catch (e) { onError(String(e)); } finally { setLoading(false); }
  }, [id, onError]);
  useEffect(() => { void load(); setEditing(false); }, [load]);
  if (loading && !detail) return <div className="p-4 text-xs text-[var(--muted)]">Загрузка карточки организации…</div>;
  if (!detail) return <div className="p-4 text-xs text-[var(--muted)]"><button type="button" className={btn} onClick={onBack}><ChevronLeft size={13} />Назад</button></div>;
  async function save() {
    setSaving(true);
    try {
      const input: OrgInput = { ...form, inn: form.inn.trim(), phones: cleanLines(phonesText), emails: cleanLines(emailsText), domains: cleanLines(domainsText) };
      await invoke("crm_update_organization", { id: detail!.id, input });
      await load(); setEditing(false); onChanged();
    } catch (e) { await dialogs.alert({ title: "Не удалось сохранить организацию", message: String(e), tone: "error" }); }
    finally { setSaving(false); }
  }
  async function setManager(managerId: number | null) {
    try { await invoke("crm_set_organization_manager", { organizationId: detail!.id, managerId }); await load(); onChanged(); }
    catch (e) { onError(String(e)); }
  }
  async function archive(archived: boolean) {
    if (archived && !await dialogs.confirm({ title: "Архивировать организацию?", message: "Карточка будет скрыта из активного списка, связи и история сохранятся.", confirmLabel: "Архивировать", danger: true })) return;
    try { await invoke("crm_archive_organization", { id: detail!.id, archived }); await load(); onChanged(); }
    catch (e) { onError(String(e)); }
  }
  const display = shortOrgName(detail);
  const tabs: [typeof sub, string][] = [["card", "Обзор"], ["contacts", `Контакты (${detail.contacts.length})`], ["history", "История"], ["docs", "Документы"], ["notes", "Заметки"], ["check", "Проверка контрагента"]];
  const editFields: [string, "inn" | "name" | "shortName" | "kpp" | "legalAddress" | "actualAddress" | "region" | "city" | "website"][] = [["ИНН", "inn"], ["Краткое название", "shortName"], ["Полное наименование", "name"], ["КПП", "kpp"], ["Юридический адрес", "legalAddress"], ["Фактический адрес", "actualAddress"], ["Регион", "region"], ["Город", "city"], ["Сайт", "website"]];
  return <div className="flex h-full min-h-0 flex-col">
    <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border)] px-3 py-2">
      <button type="button" title="Закрыть карточку" aria-label="Закрыть карточку" className={btn} onClick={onBack}><X size={13}/></button>
      <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[var(--hover)] text-[var(--accent)]"><Building2 size={20}/></div><div className="min-w-0 flex-1"><h1 className="break-words text-base font-semibold">{display}</h1><div className="text-[11px] text-[var(--muted)]">{[regionLabel(detail.city,detail.region),detail.inn?"ИНН "+detail.inn:null,detail.archivedAt?"В архиве":null].filter(Boolean).join(" · ")}</div></div>
      {onCreateTask && !detail.archivedAt && <button type="button" className={btn} onClick={()=>onCreateTask({title:"",organizationId:detail.id,managerId:detail.manager?.id??null})}>+ Задача</button>}
      <button type="button" title="Проверить контрагента" aria-label="Проверить контрагента" className={btn} onClick={() => { setEditing(false); setSub("check"); }}><ShieldCheck size={15} /></button>
      <button type="button" title="Редактировать" aria-label="Редактировать организацию" className={btn} onClick={() => { setEditing(v => !v); setSub("card"); }}><Pencil size={13} />{editing ? "Закрыть" : "Изменить"}</button>
      <button type="button" title={detail.archivedAt ? "Вернуть из архива" : "Архивировать"} aria-label={detail.archivedAt ? "Вернуть из архива" : "Архивировать"} className={btn} onClick={() => void archive(!detail.archivedAt)}><Archive size={13} /></button>
    </div>
    <div role="tablist" aria-label="Разделы организации" className="flex shrink-0 overflow-x-auto border-b border-[var(--border)] px-2 text-xs">
      {tabs.map(([id2, label]) => <button key={id2} type="button" role="tab" aria-selected={sub === id2} onClick={() => { setSub(id2); if (id2 !== "card") setEditing(false); }} className={`shrink-0 border-b-2 px-3 py-2 ${sub === id2 ? "border-[var(--accent)] text-[var(--text)]" : "border-transparent text-[var(--muted)] hover:text-[var(--text)]"}`}>{label}</button>)}
    </div>
    <div key={sub} className="min-h-0 flex-1 overflow-y-auto px-4 py-4 text-xs">
      {sub === "history" && <HistoryBox kind="organization" id={detail.id} accounts={accounts} convert={convert} onSelectEmail={onSelectEmail} />}
      {sub === "docs" && <OrgDocumentsBox id={detail.id} accounts={accounts} convert={convert} onSelectEmail={onSelectEmail} onOpenMail={onOpenMail} onOpenDocument={onOpenDocument}/>}
      {sub === "notes" && <NotesBox entityType="organization" entityId={detail.id} notes={detail.noteItems} onChange={() => void load()} error={onError} />}
      {sub === "check" && <CounterpartyCheckPanel orgId={detail.id} onError={onError} />}
      {sub === "contacts" && <div>
        {detail.contacts.map(c => {
          const title = c.name || c.email;
          const extra = [c.position, c.name ? c.email : "", c.phone].filter(Boolean).join(" · ");
          return <button type="button" key={c.id} onClick={() => onOpenContact(c.id)} className="flex w-full items-center gap-2 border-b border-[var(--border)] py-2 text-left hover:bg-[var(--hover)]"><span className="min-w-0 flex-1"><span className="block truncate font-medium">{title}</span>{extra && <span className="block truncate text-[10px] text-[var(--muted)]">{extra}</span>}</span></button>;
        })}
        {!detail.contacts.length && <p className="text-[var(--muted)]">Связанных контактов пока нет.</p>}
      </div>}
      {sub === "card" && (editing ? <div className="space-y-2">
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          {editFields.map(([label, key]) => <label key={key} className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">{label}</span><input className={`${fld} w-full`} value={String(form[key] ?? "")} disabled={key === "inn"} onChange={e => setForm(f => ({ ...f, [key]: e.target.value }))} /></label>)}
        </div>
        <button type="button" className={primary} disabled={saving} onClick={() => void save()}>{saving ? "Сохранение…" : "Сохранить изменения"}</button>
        <DaDataBox org={detail} onApplied={d => { setDetail(d); onChanged(); }} onError={onError} />
      </div> : <div className="crm-org-overview mx-auto max-w-[1120px]">
        <div className="crm-org-grid">
          <div className="min-w-0">
                    <OrganizationTasks key={detail.id} id={detail.id} onCreateTask={onCreateTask&&!detail.archivedAt?()=>onCreateTask({title:"",organizationId:detail.id,managerId:detail.manager?.id??null}):undefined} onOpenControl={onOpenControl}/>
            <div className="mt-4">        <CustomerProfilePanel
          orgId={detail.id}
          onOpenMail={(login, header) => onOpenMail ? onOpenMail(login, header) : onSelectEmail?.(convert(header, login))}
          onOpenDocument={(login, header, attachmentId) => onOpenDocument ? onOpenDocument(login, header, attachmentId) : (onOpenMail ? onOpenMail(login, header) : onSelectEmail?.(convert(header, login)))}
          onOpenControl={caseKey => onOpenControl?.(caseKey)}
          onOpenCheck={() => { setEditing(false); setSub("check"); }}
          onOpenHistory={() => setSub("history")}
          onOpenDocs={() => setSub("docs")}
          onError={onError}
        /></div>
          </div>
          <aside className="crm-org-side min-w-0 space-y-4" aria-label="Данные клиента">
            <section className="space-y-2"><h2 className="text-sm font-semibold">Ответственный</h2><select aria-label="Ответственный менеджер" className={`${fld} w-full`} value={detail.manager?.id??""} onChange={e=>void setManager(e.target.value?Number(e.target.value):null)}><option value="">Не назначен</option>{managers.filter(m=>m.active||m.id===detail.manager?.id).map(m=><option key={m.id} value={m.id}>{m.name}</option>)}</select></section>
            <section className="space-y-2 border-t border-[var(--border)] pt-3"><div className="flex items-center gap-2"><h2 className="mr-auto text-sm font-semibold">Заметки</h2><button type="button" className="text-[var(--accent)] hover:underline" onClick={()=>setSub("notes")}>{detail.noteItems.length?"Все":"Добавить"} →</button></div>
              {detail.notes&&<p className="whitespace-pre-wrap break-words leading-relaxed">{detail.notes}</p>}
              {detail.noteItems.slice(0,3).map(n=><p key={n.id} className="whitespace-pre-wrap break-words leading-relaxed">{n.body}</p>)}
              {!detail.noteItems.length&&!detail.notes&&<p className="text-[var(--muted)]">Нет заметок</p>}{detail.noteItems.length>3&&<button type="button" className="text-[var(--accent)] hover:underline" onClick={()=>setSub("notes")}>Ещё {detail.noteItems.length-3}</button>}
            </section>
            <section className="space-y-2 border-t border-[var(--border)] pt-3"><div className="flex items-center gap-2"><h2 className="mr-auto text-sm font-semibold">Контакты ({detail.contacts.length})</h2><button type="button" className="text-[var(--accent)] hover:underline" onClick={()=>setSub("contacts")}>Все →</button></div>
              {detail.contacts.slice(0,3).map(person=><button type="button" key={person.id} onClick={()=>onOpenContact(person.id)} className="block w-full min-w-0 rounded-md py-1.5 text-left hover:bg-[var(--hover)]"><span className="block truncate font-medium">{person.name||person.email}</span>{person.position&&<span className="block truncate text-[11px] text-[var(--muted)]">{person.position}</span>}<span className="block break-all text-[11px] text-[var(--muted)]">{person.email}</span></button>)}
              {!detail.contacts.length&&<p className="text-[var(--muted)]">Нет связанных контактов</p>}
              {detail.phones.slice(0,2).map(phone=><div key={phone.id} className="flex items-center gap-1"><span className="min-w-0 flex-1 break-words">{phone.phone}</span><CopyBtn value={phone.phone} label="телефон"/></div>)}
              {detail.emails.slice(0,2).map(email=><div key={email} className="flex items-center gap-1"><span className="min-w-0 flex-1 break-all">{email}</span><CopyBtn value={email} label="email"/></div>)}
            </section>
            <section className="space-y-2 border-t border-[var(--border)] pt-3"><h2 className="text-sm font-semibold">Реквизиты</h2><div className="flex items-center gap-2"><span className="text-[var(--muted)]">ИНН</span><span className="min-w-0 flex-1 tabular-nums">{detail.inn||"—"}</span><CopyBtn value={detail.inn} label="ИНН"/></div>
              <details><summary className="cursor-pointer text-[var(--accent)]">Все реквизиты и адреса</summary><div className="mt-2 space-y-2">{([["Название",detail.name],["КПП",detail.kpp],["ОГРН",detail.ogrn],["Юридический адрес",detail.legalAddress],["Фактический адрес",detail.actualAddress!==detail.legalAddress?detail.actualAddress:null],["Сайт",detail.website],["Территория",detail.serviceRegion]] as const).filter(([,value])=>!!value).map(([label,value])=><div key={label}><div className="text-[11px] text-[var(--muted)]">{label}</div><div className="flex items-start gap-1"><span className="min-w-0 flex-1 break-words">{value}</span><CopyBtn value={value??""} label={label}/></div></div>)}
                {detail.phones.slice(2).map(phone=><div key={phone.id} className="break-words">{phone.phone}</div>)}{detail.emails.slice(2).map(email=><div key={email} className="break-all">{email}</div>)}{detail.branches.map(branch=><div key={branch.id} className="border-t border-[var(--border)] pt-2">{[branch.name,branch.kpp,branch.address].filter(Boolean).join(" · ")}</div>)}
              </div></details>
            </section>
          </aside>
        </div>
      </div>)}
    </div>
  </div>;
}

function ContactDetailPanel({ id, accounts, convert, onBack, onOpenOrg, onSelectEmail, onChanged, onError,backToOrg }: { id: number;backToOrg?:boolean; accounts: Acc[]; convert: (header: unknown, login: string) => Email; onBack: () => void; onOpenOrg: (id: number) => void; onSelectEmail?: (e: Email) => void; onChanged: () => void; onError: (s: string) => void }) {
  const dialogs = useDialogs();
  const [detail, setDetail] = useState<ContactDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [sub, setSub] = useState<"data" | "history" | "notes">("data");
  const [editing, setEditing] = useState(false);
  const [form, setForm] = useState<ContactInput>({});
  const [emailsText, setEmailsText] = useState("");
  const [phonesText, setPhonesText] = useState("");
  const [orgQuery, setOrgQuery] = useState("");
  const [orgResults, setOrgResults] = useState<Org[]>([]);
  const [saving, setSaving] = useState(false);
  const load = useCallback(async () => {
    setLoading(true);
    try {
      const d = await invoke<ContactDetail>("crm_contact_detail", { id });
      setDetail(d); setForm({ firstName: d.firstName, lastName: d.lastName, middleName: d.middleName, name: d.name, position: d.position, department: d.department, notes: d.notes });
      setEmailsText(d.emails.map(e => e.email).join("\n")); setPhonesText(d.phones.map(p => p.phone).join("\n"));
    } catch (e) { onError(String(e)); } finally { setLoading(false); }
  }, [id, onError]);
  useEffect(() => { void load(); setEditing(false); setSub("data"); }, [load]);
  if (loading && !detail) return <div className="p-4 text-xs text-[var(--muted)]">Загрузка карточки контакта…</div>;
  if (!detail) return <div className="p-4 text-xs"><button type="button" className={btn} onClick={onBack}><ChevronLeft size={13} />Назад</button></div>;
  async function save() {
    setSaving(true);
    try {
      await invoke("crm_update_contact", { id: detail!.id, input: { ...form, emails: cleanLines(emailsText), phones: cleanLines(phonesText) } });
      await load(); setEditing(false); onChanged();
    } catch (e) { await dialogs.alert({ title: "Не удалось сохранить контакт", message: String(e), tone: "error" }); }
    finally { setSaving(false); }
  }
  async function archive(archived: boolean) {
    if (archived && !await dialogs.confirm({ title: "Архивировать контакт?", message: "Контакт будет скрыт из активного списка, история сохранится.", confirmLabel: "Архивировать", danger: true })) return;
    try { await invoke("crm_archive_contact", { id: detail!.id, archived }); await load(); onChanged(); } catch (e) { onError(String(e)); }
  }
  async function searchOrgs() {
    try { const res = await invoke<{ items: Org[] }>("crm_list_organizations", { filter: { query: orgQuery, sort: "name", limit: 20 } }); setOrgResults(res.items); } catch (e) { onError(String(e)); }
  }
  async function linkOrg(orgId: number) {
    try { await invoke("crm_link_contact_organization", { contactId: detail!.id, organizationId: orgId }); await load(); onChanged(); }
    catch (e) { onError(String(e)); }
  }
  async function unlinkOrg(orgId: number) {
    try { await invoke("crm_unlink_contact_organization", { contactId: detail!.id, organizationId: orgId }); await load(); onChanged(); }
    catch (e) { onError(String(e)); }
  }
  const display = detail.name || [detail.lastName, detail.firstName, detail.middleName].filter(Boolean).join(" ") || detail.email;
  const emailList = detail.emails.length ? detail.emails : detail.email ? [{ email: detail.email, isPrimary: true }] : [];
  return <div className="flex h-full min-h-0 flex-col">
    <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border)] px-3 py-2">
      <button type="button" className={btn} onClick={onBack}><ChevronLeft size={13} />{backToOrg?"К организации":"К списку"}</button>
      <div className="min-w-0 flex-1"><div className="truncate text-sm font-semibold">{display}</div>{[detail.position, detail.archivedAt ? "в архиве" : ""].filter(Boolean).length > 0 && <div className="truncate text-[11px] text-[var(--muted)]">{[detail.position, detail.archivedAt ? "в архиве" : ""].filter(Boolean).join(" · ")}</div>}</div>
      <button type="button" className={btn} onClick={() => setEditing(v => !v)}><Pencil size={13} />{editing ? "Закрыть" : "Изменить"}</button>
      <button type="button" title={detail.archivedAt ? "Вернуть из архива" : "Архивировать"} aria-label={detail.archivedAt ? "Вернуть из архива" : "Архивировать"} className={btn} onClick={() => void archive(!detail.archivedAt)}><Archive size={13} /></button>
    </div>
    <div role="tablist" aria-label="Разделы контакта" className="flex shrink-0 border-b border-[var(--border)] px-2 text-xs">
      {(["data", "history", "notes"] as const).map(id2 => <button key={id2} type="button" role="tab" aria-selected={sub === id2} onClick={() => setSub(id2)} className={`border-b-2 px-3 py-2 ${sub === id2 ? "border-[var(--accent)] text-[var(--text)]" : "border-transparent text-[var(--muted)] hover:text-[var(--text)]"}`}>{id2 === "data" ? "Данные" : id2 === "history" ? "История" : "Заметки"}</button>)}
    </div>
    <div className="min-h-0 flex-1 overflow-y-auto p-3 text-xs">
      {sub === "history" && <HistoryBox kind="contact" id={detail.id} accounts={accounts} convert={convert} onSelectEmail={onSelectEmail} />}
      {sub === "notes" && <NotesBox entityType="contact" entityId={detail.id} notes={detail.noteItems} onChange={() => void load()} error={onError} />}
      {sub === "data" && (editing ? <div className="space-y-2">
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
          {([["Фамилия", "lastName"], ["Имя", "firstName"], ["Отчество", "middleName"], ["Имя полностью", "name"], ["Должность", "position"], ["Подразделение", "department"]] as const).map(([label, key]) => <label key={key} className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">{label}</span><input className={`${fld} w-full`} value={String(form[key] ?? "")} onChange={e => setForm(f => ({ ...f, [key]: e.target.value }))} /></label>)}
        </div>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2"><label className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">Email (по одному в строке)</span><textarea rows={2} className={area} value={emailsText} onChange={e => setEmailsText(e.target.value)} /></label><label className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">Телефоны</span><textarea rows={2} className={area} value={phonesText} onChange={e => setPhonesText(e.target.value)} /></label></div>
        <label className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">Заметка</span><textarea rows={2} className={area} value={form.notes ?? ""} onChange={e => setForm(f => ({ ...f, notes: e.target.value }))} /></label>
        <button type="button" className={primary} disabled={saving} onClick={() => void save()}>{saving ? "Сохранение…" : "Сохранить изменения"}</button>
      </div> : <div className="space-y-3">
        {(emailList.length > 0 || detail.phones.length > 0) && <div className="space-y-1">
          {emailList.map(e => <div key={e.email} className="flex items-center gap-1"><span className="min-w-0 break-all">{e.email}</span>{e.isPrimary && <span className="rounded bg-[var(--selected)] px-1 text-[10px]">основной</span>}<CopyBtn value={e.email} label="email" /></div>)}
          {detail.phones.map(p => <div key={p.id} className="flex items-center gap-1"><span>{p.phone}</span><CopyBtn value={p.phone} label="телефон" /></div>)}
        </div>}
        <div>{detail.organizations.length > 0 && <div className="mb-1 text-[11px] text-[var(--muted)]">Организации</div>}{detail.organizations.map(o => <div key={o.id} className="flex items-center gap-1 border-t border-[var(--border)] py-1.5"><button type="button" onClick={() => onOpenOrg(o.id)} className="min-w-0 flex-1 truncate text-left hover:underline">{o.name || `ИНН ${o.inn}`}{o.name && <> · <span className="font-mono">{o.inn}</span></>}</button><button type="button" title="Отвязать организацию" aria-label="Отвязать организацию" className="rounded p-1 text-[var(--error)] hover:bg-[var(--hover)]" onClick={() => void unlinkOrg(o.id)}><X size={12} /></button></div>)}</div>
        <div className="space-y-1"><div className="text-[11px] text-[var(--muted)]">Привязать организацию</div><div className="flex gap-1"><input aria-label="Поиск организации" placeholder="Название или ИНН" className={`${fld} min-w-0 flex-1`} value={orgQuery} onChange={e => setOrgQuery(e.target.value)} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); void searchOrgs(); } }} /><button type="button" className={btn} onClick={() => void searchOrgs()}><Search size={12} />Найти</button></div>{orgResults.map(o => <button type="button" key={o.id} className="block w-full border-t border-[var(--border)] py-1 text-left hover:bg-[var(--hover)]" onClick={() => void linkOrg(o.id)}><span className="font-medium">{o.name || `ИНН ${o.inn}`}</span>{o.name && <span className="ml-1 font-mono text-[10px] text-[var(--muted)]">{o.inn}</span>}</button>)}</div>
        {detail.notes && <div><div className="text-[11px] text-[var(--muted)]">Заметка</div><p className="whitespace-pre-wrap break-words">{detail.notes}</p></div>}
      </div>)}
    </div>
  </div>;
}

const REVIEW_LABELS: Record<string, string> = {
  ambiguous_domain: "Домен связан с несколькими организациями",
  ambiguous_organization: "Найдено несколько организаций",
  contact_organization: "Конфликт привязки контакта к организации",
  role_address: "Общий или ролевой адрес",
  branch_candidate: "Другой КПП у известной организации",
  new_contact: "Новый контакт требует проверки",
  new_organization: "Организация с неполными или спорными данными",
  existing_organization: "Связь с существующей организацией",
  move_rejected: "Перемещение не выполнено",
};
const REVIEW_NEEDS_ORG = ["ambiguous_domain", "ambiguous_organization", "branch_candidate", "contact_organization"];

function payloadString(v: unknown): string {
  if (typeof v === "string") return v;
  if (typeof v === "number") return String(v);
  return "";
}

function ReviewTab({ onError }: { onError: (s: string) => void }) {
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [review, setReview] = useState<ReviewItem[]>([]);
  const [orgs, setOrgs] = useState<Org[]>([]);
  const [status, setStatus] = useState<Status | null>(null);
  const [loading, setLoading] = useState(false);
  const seq = useRef(0);
  const [kindFilter, setKindFilter] = useState("");
  const [orgChoice, setOrgChoice] = useState<Record<number, string>>({});
  const load = useCallback(async () => {
    const my = ++seq.current; setLoading(true);
    try {
      const [p, r, s, o] = await Promise.all([
        invoke<Proposal[]>("crm_list_proposals", { kind: null, status: "pending" }),
        invoke<ReviewItem[]>("crm_list_review_items", { kind: kindFilter || null, status: "pending", limit: 200 }),
        invoke<Status>("crm_extraction_status"),
        invoke<{ items: Org[] }>("crm_list_organizations", { filter: { query: null, sort: "name", limit: 200 } }),
      ]);
      if (my !== seq.current) return;
      setProposals(p); setReview(r); setStatus(s); setOrgs(o.items);
    } catch (e) { if (my === seq.current) onError(String(e)); }
    finally { if (my === seq.current) setLoading(false); }
  }, [kindFilter, onError]);
  useEffect(() => { void load(); }, [load]);
  async function decide(id: number, accept: boolean) {
    try { await invoke("crm_confirm_proposal", { id, accept }); await load(); } catch (e) { onError(String(e)); }
  }
  async function resolve(item: ReviewItem, action: "confirm" | "reject") {
    if (action === "confirm") {
      const requiresOrg = REVIEW_NEEDS_ORG.includes(item.kind);
      const orgId = item.organizationId ?? (orgChoice[item.id] ? Number(orgChoice[item.id]) : null);
      if (requiresOrg && !orgId) {
        onError("Выберите организацию для подтверждения");
        return;
      }
      try { await invoke("crm_resolve_review_item", { id: item.id, action, organizationId: orgId, contactId: item.contactId ?? null }); await load(); }
      catch (e) { onError(String(e)); }
    } else {
      try { await invoke("crm_resolve_review_item", { id: item.id, action, organizationId: null, contactId: null }); await load(); } catch (e) { onError(String(e)); }
    }
  }
  async function togglePause() {
    if (!status) return;
    try { setStatus(await invoke<Status>("crm_set_extraction_paused", { paused: !status.paused })); } catch (e) { onError(String(e)); }
  }
  async function processBatch() {
    try { await invoke("crm_process_batch", { limit: 20 }); await load(); } catch (e) { onError(String(e)); }
  }
  return <div className="min-h-0 flex-1 overflow-y-auto p-3 text-xs space-y-3">
    {status && <div className="flex flex-wrap items-center gap-2 rounded border border-[var(--border)] p-2">
      <span>Локальные: всего {status.totalLocal} · доступно {status.availableLocal} · обработано v{status.algorithmVersion} {status.doneLocal} · осталось {status.pendingLocal} · ошибки {status.failedLocal}</span>
      <span className="text-[var(--muted)]">Письма: всего {status.totalMessages} · доступно {status.availableMessages} · обработано v{status.algorithmVersion} {status.doneMessages} · осталось {status.pendingMessages} · ошибки {status.failedMessages}</span>
      <span>Предложения: {status.pendingProposalsContacts} контактов, {status.pendingProposalsOrganizations} организаций</span>
      <span>Проверка: {status.pendingReview}</span>
      <button type="button" className={btn} onClick={() => void togglePause()}>{status.paused ? <><Play size={12} />Продолжить</> : <><Pause size={12} />Пауза</>}</button>
      <button type="button" className={btn} disabled={status.paused} onClick={() => void processBatch()}>Обработать пакет</button>
      <button type="button" className={btn} onClick={() => void load()}><RefreshCw size={12} className={loading ? "animate-spin" : ""} /></button>
    </div>}
    <section>
      <h3 className="mb-1 text-[11px] font-semibold uppercase text-[var(--muted)]">Требующие проверки ({review.length})</h3>
      <div className="mb-2 flex items-center gap-2"><select aria-label="Тип проверки" className={fld} value={kindFilter} onChange={e => setKindFilter(e.target.value)}><option value="">Все типы</option>{Object.entries(REVIEW_LABELS).map(([k, label]) => <option key={k} value={k}>{label}</option>)}</select></div>
      {review.map(item => {
        const p = item.payload ?? {};
        const title = item.organizationName || item.contactName || item.email || (item.inn ? `ИНН ${item.inn}` : `Запись #${item.id}`);
        const company = payloadString(p.company);
        const address = payloadString(p.address);
        const region = payloadString(p.region);
        const city = payloadString(p.city);
        const phone = payloadString(p.phone) || (Array.isArray(p.phones) ? payloadString(p.phones[0]) : "");
        const requisites = [
          item.inn ? `ИНН ${item.inn}` : "",
          item.kpp ? `КПП ${item.kpp}` : "",
          company && company !== title ? company : "",
          address,
          [region, city].filter(Boolean).join(", "),
          item.email,
          phone,
        ].filter(Boolean).join(" · ");
        const source = [item.message_id, item.local_id != null ? `письмо #${item.local_id}` : ""].filter(Boolean).join(" · ");
        const requiresOrg = REVIEW_NEEDS_ORG.includes(item.kind) && !item.organizationId;
        return <div key={item.id} className="mb-1 flex flex-wrap items-start gap-2 rounded border border-[var(--border)] p-2">
          <div className="min-w-0 flex-1 space-y-1">
            <div className="font-medium break-words">{title}</div>
            <div className="text-[var(--text-secondary)]">{REVIEW_LABELS[item.kind] || "Требуется проверка связи или реквизитов"}</div>
            {requisites && <div className="text-[var(--muted)] break-words">{requisites}</div>}
            {source && <div className="text-[10px] text-[var(--muted)]">Источник — письмо: {source}{item.source ? ` (${item.source})` : ""}</div>}
            {requiresOrg && <select aria-label={`Организация для проверки #${item.id}`} className={`${fld} mt-1 w-full`} value={orgChoice[item.id] ?? ""} onChange={e => setOrgChoice(v => ({ ...v, [item.id]: e.target.value }))}><option value="">Выберите организацию…</option>{orgs.map(o => <option key={o.id} value={o.id}>{o.name || o.shortName || `ИНН ${o.inn}`}</option>)}</select>}
          </div>
          <span className="text-[10px] text-[var(--muted)]">{Math.round(item.confidence * 100)}%</span>
          <button type="button" className={btn} onClick={() => void resolve(item, "confirm")}><Check size={12} />Подтвердить</button>
          <button type="button" className={btn} onClick={() => void resolve(item, "reject")}><Ban size={12} />Отклонить</button>
        </div>;
      })}
      {!review.length && <p className="rounded border border-dashed border-[var(--border)] p-4 text-center text-[var(--muted)]">Нет элементов, требующих проверки</p>}
    </section>
    <section>
      <h3 className="mb-1 text-[11px] font-semibold uppercase text-[var(--muted)]">Предложения по данным ({proposals.length})</h3>
      <p className="mb-2 text-[var(--muted)]">Обычные однозначные контакты и организации с достоверным ИНН и названием создаются автоматически. Здесь остаются только спорные случаи.</p>
      {proposals.map(p => {
        const title = p.kind === "contact" ? (p.name || p.email || "Контакт") : (p.company || `ИНН ${p.inn}`);
        const requisites = p.kind === "contact"
          ? [p.email, p.phone, p.position, p.company].filter(Boolean).join(" · ")
          : [`ИНН ${p.inn}`, p.kpp && `КПП ${p.kpp}`, p.region, p.address].filter(Boolean).join(" · ");
        const source = [p.message_id, p.local_id != null ? `письмо #${p.local_id}` : ""].filter(Boolean).join(" · ");
        const reason = p.kind === "contact" ? "Контакт требует подтверждения" : "Недостаточно достоверных данных для автоматического создания организации";
        return <div key={p.id} className="mb-1 flex items-center gap-2 rounded border border-[var(--border)] p-2">
          <span className="rounded bg-[var(--selected)] px-1.5 py-0.5 text-[10px]">{p.kind === "contact" ? "Контакт" : "Организация"}</span>
          <div className="min-w-0 flex-1">
            <div className="truncate font-medium">{title}</div>
            <div className="truncate text-[var(--muted)]">{reason}</div>
            {requisites && <div className="truncate text-[var(--muted)]">{requisites}</div>}
            {source && <div className="truncate text-[10px] text-[var(--muted)]">Источник — письмо: {source}</div>}
          </div>
          <span className="text-[10px] text-[var(--muted)]">{Math.round(p.confidence * 100)}% · {p.samples}</span>
          <button type="button" title="Подтвердить" aria-label="Подтвердить предложение" className={btn} onClick={() => void decide(p.id, true)}><Check size={13} /></button>
          <button type="button" title="Отклонить" aria-label="Отклонить предложение" className={btn} onClick={() => void decide(p.id, false)}><Ban size={13} /></button>
        </div>;
      })}
      {!proposals.length && <p className="rounded border border-dashed border-[var(--border)] p-4 text-center text-[var(--muted)]">Нет предложений, требующих проверки</p>}
    </section>
  </div>;
}

function DupesTab({ onError }: { onError: (s: string) => void }) {
  const dialogs = useDialogs();
  const [kind, setKind] = useState("");
  const [dupes, setDupes] = useState<DuplicatePair[]>([]);
  const [loading, setLoading] = useState(false);
  const [preview, setPreview] = useState<MergePreview | null>(null);
  const [pair, setPair] = useState<{ kind: string; source: DuplicateEntity; target: DuplicateEntity } | null>(null);
  const [choices, setChoices] = useState<Record<string, "source" | "target">>({});
  const load = useCallback(async () => {
    setLoading(true);
    try { setDupes(await invoke<DuplicatePair[]>("crm_duplicate_pairs", { kind: kind || null })); }
    catch (e) { onError(String(e)); } finally { setLoading(false); }
  }, [kind, onError]);
  useEffect(() => { void load(); }, [load]);
  async function openPreview(kindVal: string, source: DuplicateEntity, target: DuplicateEntity) {
    onError(""); setPreview(null); setChoices({});
    try {
      const p = await invoke<MergePreview>("crm_merge_preview", { kind: kindVal, sourceId: source.id, targetId: target.id });
      setPair({ kind: kindVal, source, target }); setPreview(p);
    } catch (e) { await dialogs.alert({ title: "Не удалось построить предварительный просмотр", message: String(e), tone: "error" }); }
  }
  async function confirmMerge() {
    if (!pair) return;
    const ok = await dialogs.confirm({ title: "Объединить записи?", message: `Запись «${pair.source.title}» будет объединена с «${pair.target.title}». Связанные письма, контакты, заметки и реквизиты будут перенесены. Исходная запись сохранится в журнале объединений.`, confirmLabel: "Объединить", danger: true });
    if (!ok) return;
    try {
      const payload: Record<string, string> = {};
      for (const c of preview?.conflicts ?? []) { const pick = choices[c.field]; if (pick) payload[c.field] = pick; }
      await invoke("crm_merge_entities", { kind: pair.kind, sourceId: pair.source.id, targetId: pair.target.id, choices: payload });
      dialogs.notify("Записи объединены", "success");
      setPair(null); setPreview(null); await load();
    } catch (e) { await dialogs.alert({ title: "Не удалось объединить записи", message: String(e), tone: "error" }); }
  }
  return <div className="min-h-0 flex-1 overflow-y-auto p-3 text-xs space-y-2">
    <div className="flex flex-wrap items-center gap-2"><select aria-label="Тип дублей" className={fld} value={kind} onChange={e => setKind(e.target.value)}><option value="">Организации и контакты</option><option value="organization">Организации</option><option value="contact">Контакты</option></select><button type="button" className={btn} onClick={() => void load()}><RefreshCw size={12} className={loading ? "animate-spin" : ""} />Проверить снова</button></div>
    {pair && preview && <div role="dialog" aria-label="Предварительный просмотр объединения" className="space-y-2 rounded border border-[var(--accent)] p-3">
      <div className="flex items-center gap-2"><AlertTriangle size={14} className="text-[var(--warning)]" /><h3 className="font-semibold">Предварительный просмотр объединения</h3><button type="button" title="Отмена" aria-label="Отмена объединения" className="ml-auto rounded p-1 hover:bg-[var(--hover)]" onClick={() => { setPair(null); setPreview(null); }}><X size={13} /></button></div>
      <p>Основная запись: <b>{pair.target.title}</b>. Присоединяемая: <b>{pair.source.title}</b>.</p>
      {preview.warnings.map((w, i) => <p key={i} className="text-[var(--warning)]">{w}</p>)}
      {Object.keys(preview.links).filter(k => Number(preview.links[k]) > 0).length > 0 && <p className="text-[var(--muted)]">Будет перенесено: {Object.entries(preview.links).filter(([, v]) => v > 0).map(([k, v]) => `${k}: ${v}`).join(", ")}</p>}
      {preview.conflicts.length > 0 && <div className="space-y-1"><div className="text-[var(--muted)]">Расхождения полей — выберите значение основной записи:</div>{preview.conflicts.map(c => <div key={c.field} className="grid grid-cols-1 gap-1 rounded bg-[var(--selected)] p-1.5 sm:grid-cols-3"><span className="font-medium">{c.label}</span><button type="button" className={`${btn} justify-start text-left ${choices[c.field] !== "source" ? "border-[var(--accent)]" : ""}`} onClick={() => setChoices(x => ({ ...x, [c.field]: "target" }))}>Основная: {c.targetValue || "—"}</button><button type="button" className={`${btn} justify-start text-left ${choices[c.field] === "source" ? "border-[var(--accent)]" : ""}`} onClick={() => setChoices(x => ({ ...x, [c.field]: "source" }))}>Присоединяемая: {c.sourceValue || "—"}</button></div>)}</div>}
      <div className="flex gap-2"><button type="button" className={primary} onClick={() => void confirmMerge()}>Объединить</button><button type="button" className={btn} onClick={() => { setPair(null); setPreview(null); }}>Отмена</button></div>
    </div>}
    {dupes.map((p, i) => <div key={`${p.kind}-${p.left.id}-${p.right.id}-${i}`} className="rounded border border-[var(--border)] p-2">
      <div className="flex flex-wrap items-center gap-2"><span className="rounded bg-[var(--selected)] px-1.5 py-0.5 text-[10px]">{p.kind === "organization" ? "Организация" : "Контакт"}</span><span className="font-medium">{p.left.title}</span><span className="text-[var(--muted)]">↔</span><span className="font-medium">{p.right.title}</span><span className="ml-auto text-[10px] text-[var(--muted)]">{Math.round(p.score * 100)}% · {p.reasons.join(", ")}</span></div>
      <div className="mt-1 flex flex-wrap gap-1"><button type="button" className={btn} onClick={() => void openPreview(p.kind, p.right, p.left)}>Оставить «{p.left.title}»</button><button type="button" className={btn} onClick={() => void openPreview(p.kind, p.left, p.right)}>Оставить «{p.right.title}»</button></div>
    </div>)}
    {!dupes.length && !loading && <p className="rounded border border-dashed border-[var(--border)] p-6 text-center text-[var(--muted)]">Возможных дублей не найдено</p>}
  </div>;
}

const REGION_GROUP_NAMES = ["Шевченко", "Лиля и Света", "Олеся", "Общие"] as const;

function ManagerColors({managers,colors,onSave,onError}:{managers:Manager[];colors:Record<string,string>;onSave:(colors:Record<string,string>)=>Promise<void>;onError:(s:string)=>void}){
  const [draft,setDraft]=useState(colors);
  const [saving,setSaving]=useState(false);
  useEffect(()=>setDraft(colors),[colors]);
  const dirty=JSON.stringify(draft)!==JSON.stringify(colors);
  async function save(){
    setSaving(true);
    try{await onSave(draft);}catch(e){onError(String(e));}finally{setSaving(false);}
  }
  return <section className="space-y-3 rounded border border-[var(--border)] p-3">
    <h3 className="text-sm font-semibold">Цвета менеджеров в списке писем</h3>
    <p className="text-[var(--muted)]">Нажмите на цвет, чтобы выбрать любой оттенок.</p>
    <div className="grid gap-2 sm:grid-cols-2">
      {managers.filter(m=>m.active).map(m=>{
        const key=managerColorKey(m.name);
        const color=managerAvatarColor(m.name,draft);
        return <label key={m.id} className="flex items-center gap-2 rounded border border-[var(--border)] p-2">
          <input type="color" aria-label={`Цвет: ${m.name}`} value={color} disabled={saving} onChange={e=>setDraft(old=>({...old,[key]:e.target.value}))} className="h-8 w-10 cursor-pointer rounded bg-transparent"/>
          <span className="min-w-0 flex-1 truncate">{m.name}</span>
          <span className="text-[10px] text-[var(--muted)]">{color.toUpperCase()}</span>
        </label>;
      })}
    </div>
    <div className="flex flex-wrap gap-2">
      <button type="button" className={primary} disabled={!dirty||saving} onClick={()=>void save()}>{saving?"Сохранение…":"Сохранить цвета"}</button>
      <button type="button" className={btn} disabled={saving} onClick={()=>setDraft({})}>По умолчанию</button>
    </div>
  </section>;
}

function RulesTab({ onError, managerColors, onSaveManagerColors, workManagerIds, onSaveWorkManagerIds }: { workManagerIds:number[]; onSaveWorkManagerIds?:(ids:number[])=>Promise<void>; onError: (s: string) => void; managerColors:Record<string,string>; onSaveManagerColors?:(colors:Record<string,string>)=>Promise<void> }) {
  const dialogs = useDialogs();
  const [managers, setManagers] = useState<Manager[]>([]);
  const [rules, setRules] = useState<Rule[]>([]);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [inputs, setInputs] = useState<Record<string, string>>({});
  const [scopeSaving,setScopeSaving]=useState(false);
  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [ms, rs] = await Promise.all([
        invoke<Manager[]>("crm_list_managers"),
        invoke<Rule[]>("crm_list_assignment_rules"),
      ]);
      setManagers(ms); setRules(rs);
    } catch (e) { onError(String(e)); } finally { setLoading(false); }
  }, [onError]);
  useEffect(() => { void load(); }, [load]);
  async function addRegion(group: string) {
    const region = (inputs[group] || "").trim();
    const manager = managers.find(m => m.name.trim().toLowerCase() === group.toLowerCase());
    if (!region) return;
    if (!manager) { onError(`Группа «${group}» не найдена среди менеджеров`); return; }
    setBusy(true);
    try {
      await invoke("crm_save_assignment_rule", { input: { name: `${group}: ${region}`, enabled: true, priority: 100, kind: "territory", organizationId: null, region, federalDistrict: null, city: null, managerId: manager.id, autoMove: false, targetFolder: null } });
      setInputs(old => ({ ...old, [group]: "" }));
      await load();
    } catch (e) { await dialogs.alert({ title: "Не удалось добавить регион", message: String(e), tone: "error" }); }
    finally { setBusy(false); }
  }
  async function removeRule(rule: Rule) {
    if (!await dialogs.confirm({ title: "Удалить регион из группы?", message: `Регион «${rule.region || rule.name}» будет убран из группы «${rule.managerName}». Уже назначенные организации сохранят менеджера.`, confirmLabel: "Удалить", danger: true })) return;
    try { await invoke("crm_delete_assignment_rule", { id: rule.id }); await load(); } catch (e) { onError(String(e)); }
  }
  return <div className="min-h-0 flex-1 overflow-y-auto p-3 text-xs space-y-4">
    {onSaveWorkManagerIds&&<section className="space-y-2 rounded border border-[var(--border)] p-3"><h3 className="font-semibold">Моя рабочая область</h3><p className="text-[var(--muted)]">Менеджеры и общие группы для персонального фильтра контроля и аналитики. Назначения клиентов не меняются.</p><div className="flex flex-wrap gap-3">{managers.filter(m=>m.active||workManagerIds.includes(m.id)).map(m=><label key={m.id} className="flex items-center gap-1.5"><input type="checkbox" checked={workManagerIds.includes(m.id)} disabled={scopeSaving} onChange={async e=>{const ids=e.target.checked?[...workManagerIds,m.id]:workManagerIds.filter(id=>id!==m.id);setScopeSaving(true);try{await onSaveWorkManagerIds(ids);}catch(error){onError(String(error));}finally{setScopeSaving(false);}}}/>{m.name}{!m.active?" (неактивен)":""}</label>)}</div>{!workManagerIds.length&&<p className="text-[var(--muted)]">Ничего не выбрано: личная выборка пуста.</p>}</section>}
    {onSaveManagerColors&&<ManagerColors managers={managers} colors={managerColors} onSave={onSaveManagerColors} onError={onError}/>}
    <p className="text-[var(--muted)]">Регионы распределены между четырьмя группами. Один регион может быть только в одной группе. Ручное назначение менеджера имеет приоритет; неизвестный регион или регион без правила остаётся без менеджера. «Общие» — конкретная группа регионов. Изменения сохраняются сразу.</p>
    {REGION_GROUP_NAMES.map(group => {
      const manager = managers.find(m => m.name.trim().toLowerCase() === group.toLowerCase());
      const groupRules = manager ? rules.filter(r => r.kind === "territory" && r.managerId === manager.id && r.region) : [];
      return <section key={group} className="space-y-2 rounded border border-[var(--border)] p-3">
        <h3 className="text-[11px] font-semibold uppercase text-[var(--muted)]">{group} ({groupRules.length})</h3>
        {!manager && !loading && <p className="text-[var(--error)]">Группа не найдена среди менеджеров.</p>}
        <div className="flex flex-wrap gap-1">
          {groupRules.map(r => <span key={r.id} className="inline-flex items-center gap-1 rounded bg-[var(--selected)] px-2 py-0.5">{r.region}<button type="button" title="Убрать регион" aria-label={`Убрать регион ${r.region} из группы ${group}`} disabled={busy} className="rounded p-0.5 text-[var(--error)] hover:bg-[var(--hover)]" onClick={() => void removeRule(r)}><X size={11} /></button></span>)}
          {!groupRules.length && !loading && <span className="text-[var(--muted)]">Регионы не добавлены</span>}
        </div>
        <div className="flex gap-1">
          <input aria-label={`Добавить регион в группу ${group}`} placeholder="Новый регион" className={`${fld} min-w-0 flex-1`} value={inputs[group] || ""} disabled={!manager || busy} onChange={e => setInputs(old => ({ ...old, [group]: e.target.value }))} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); void addRegion(group); } }} />
          <button type="button" className={primary} disabled={!manager || busy || !(inputs[group] || "").trim()} onClick={() => void addRegion(group)}><Plus size={12} />Добавить</button>
        </div>
      </section>;
    })}
  </div>;
}

function MailPreview({ email, accounts, onClose, onOpen }: { email: Email; accounts: Acc[]; onClose: () => void; onOpen: () => void }) {
  const [data, setData] = useState<HydratedMail | null>(null);
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    let active = true;
    const owner = accounts.find(a => a.login === email.account);
    if (!owner || !email.remote) { setLoading(false); return; }
    void invoke<HydratedMail>("hydrate_mail", { ...owner, ...email.remote })
      .then(result => { if (active) setData(result); })
      .catch(() => {})
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [email, accounts]);
  const body = data?.text || email.body || "";
  return <div className="absolute inset-0 z-10 flex items-center justify-center bg-black/20 p-4" onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
    <section role="dialog" aria-modal="true" aria-label="Предпросмотр письма" onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } }} className="flex max-h-[72vh] w-full max-w-[640px] flex-col overflow-hidden rounded-xl border border-[var(--border)] bg-[var(--surface)] shadow-[var(--elevation)]">
      <header className="flex shrink-0 items-start gap-3 border-b border-[var(--border)] p-3">
        <div className="min-w-0 flex-1"><h3 className="break-words text-sm font-semibold">{email.subject || "(без темы)"}</h3><p className="mt-1 break-words text-xs text-[var(--muted)]">{email.sender} · {email.date}</p></div>
        <button type="button" autoFocus aria-label="Закрыть предпросмотр" className={btn} onClick={onClose}><X size={16}/></button>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto p-4 text-sm" onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } }}>
        {loading ? <p className="text-[var(--muted)]">Загрузка…</p> : <><div className="whitespace-pre-wrap break-words">{body || email.preview || "Текст недоступен локально. Откройте переписку для полного просмотра."}</div>{!body && email.preview && <p className="mt-2 text-xs text-[var(--muted)]">Показан только фрагмент письма.</p>}{!!(data?.attachments ?? email.attachments)?.length && <div className="mt-3 space-y-1 border-t border-[var(--border)] pt-2">{(data?.attachments ?? email.attachments ?? []).map((a,i) => <p key={i} className="break-words text-xs"><Paperclip size={12} className="mr-1 inline"/>{a.filename}</p>)}</div>}</>}
      </div>
      <footer className="flex shrink-0 justify-end gap-2 border-t border-[var(--border)] p-3"><button type="button" className={btn} onClick={onClose}>Закрыть</button><button type="button" className={primary} onClick={onOpen}><ExternalLink size={13}/>Перейти к переписке</button></footer>
    </section>
  </div>;
}

export default function CrmWorkspace({ initialTab = "orgs", initialSelectionId = null, state, onStateChange, accounts = [], convert, onSelectEmail, onOpenMail, onOpenDocument, onOpenControl, onCreateTask, onClose, managerColors = {}, onSaveManagerColors, workManagerIds = [], onSaveWorkManagerIds }: { workManagerIds?:number[]; onSaveWorkManagerIds?:(ids:number[])=>Promise<void>; managerColors?:Record<string,string>; onSaveManagerColors?:(colors:Record<string,string>)=>Promise<void>; initialTab?: Tab; initialSelectionId?: number | null; state?: CrmState; onStateChange?: (state: CrmState) => void; accounts?: Acc[]; convert?: (header: unknown, login: string) => Email; onSelectEmail?: (email: Email) => void; onOpenMail?: (login: string, header: unknown) => void; onOpenDocument?: (login: string, header: unknown, attachmentId: number) => void; onOpenControl?: (caseKey?: string) => void; onCreateTask?: (seed: import("./TasksPanel").TaskSeed) => void; onClose?: () => void }) {
  const dialogs = useDialogs();
  const startTab = state?.tab ?? initialTab;
  const [tab, setTab] = useState<Tab>(startTab);
  const [settingsOpen, setSettingsOpen] = useState(startTab === "review" || startTab === "dupes" || startTab === "rules");
  const [creating, setCreating] = useState(false);
  const [previewMail, setPreviewMail] = useState<Email | null>(null);
  const [query, setQuery] = useState(state?.query ?? "");
  const [debouncedQuery, setDebouncedQuery] = useState(query);
  const [sort, setSort] = useState(state?.sort??"name");
  const [archived, setArchived] = useState(state?.archived??false);
  const [groupFilter, setGroupFilter] = useState(state?.groupFilter??"");
  const [incompleteOnly,setIncompleteOnly]=useState(state?.incompleteOnly??false);
  const [orgs, setOrgs] = useState<Org[]>([]);
  const [contacts, setContacts] = useState<Contact[]>([]);
  const [orgTotal, setOrgTotal] = useState(0);
  const [contactTotal, setContactTotal] = useState(0);
  const [orgNext, setOrgNext] = useState<number | null>(null);
  const [contactNext, setContactNext] = useState<number | null>(null);
  const [selectedOrgId, setSelectedOrgId] = useState<number | null>(state ? state.orgId : startTab === "orgs" ? initialSelectionId : null);
  const [selectedContactId, setSelectedContactId] = useState<number | null>(state ? state.contactId : startTab === "contacts" ? initialSelectionId : null);
  const [orgSub,setOrgSub]=useState<OrgSub>(state?.orgSub??"card");
  const [contactFromOrg,setContactFromOrg]=useState<number|null>(state?.contactFromOrg??null);
  const selectOrg=(id:number|null)=>{if(id!==selectedOrgId)setOrgSub("card");setSelectedOrgId(id);};
  const [managers, setManagers] = useState<Manager[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [newInn, setNewInn] = useState(""); const [newOrgName, setNewOrgName] = useState("");
  const [newEmail, setNewEmail] = useState(""); const [newContactName, setNewContactName] = useState("");
  const seq = useRef(0);
  const convertFn = useCallback((header: unknown, login: string): Email => convert ? convert(header, login) : ({ id: 0, account: login, folder: "", sender: "", address: "", subject: "", preview: "", date: "", color: "#888", attachments: [] } as unknown as Email), [convert]);

  useEffect(() => { const t = window.setTimeout(() => setDebouncedQuery(query.trim()), 220); return () => window.clearTimeout(t); }, [query]);
  const stateChanged = useRef(onStateChange); stateChanged.current = onStateChange;
  useEffect(() => { stateChanged.current?.({tab,query,orgId:selectedOrgId,contactId:selectedContactId,orgSub,contactFromOrg,sort,archived,groupFilter,incompleteOnly}); }, [tab,query,selectedOrgId,selectedContactId,orgSub,contactFromOrg,sort,archived,groupFilter,incompleteOnly]);

  const loadList = useCallback(async (append = false) => {
    if (tab !== "orgs" && tab !== "contacts") return;
    const my = ++seq.current; setLoading(true); setError("");
    try {
      if (tab === "orgs") {
        const offset = append ? orgNext : 0;
        const res = await invoke<{ items: Org[]; total: number; nextOffset: number | null }>("crm_list_organizations", { filter: { query: debouncedQuery || null, sort, offset: offset ?? 0, limit: 100, archived, managerGroup: groupFilter || null, incomplete:incompleteOnly } });
        if (my !== seq.current) return;
        setOrgs(old => append ? [...old, ...res.items] : res.items); setOrgTotal(res.total); setOrgNext(res.nextOffset ?? null);
      } else {
        const offset = append ? contactNext : 0;
        const res = await invoke<{ items: Contact[]; total: number; nextOffset: number | null }>("crm_list_contacts", { filter: { query: debouncedQuery || null, sort, offset: offset ?? 0, limit: 100, archived } });
        if (my !== seq.current) return;
        setContacts(old => append ? [...old, ...res.items] : res.items); setContactTotal(res.total); setContactNext(res.nextOffset ?? null);
      }
    } catch (e) { if (my === seq.current) setError(String(e)); }
    finally { if (my === seq.current) setLoading(false); }
  }, [tab, debouncedQuery, sort, archived, groupFilter, incompleteOnly, orgNext, contactNext]);
  useEffect(() => { if (tab === "orgs" || tab === "contacts") void loadList(false); /* eslint-disable-next-line react-hooks/exhaustive-deps */ }, [tab, debouncedQuery, sort, archived, groupFilter, incompleteOnly]);
  useEffect(() => { void invoke<Manager[]>("crm_list_managers").then(setManagers).catch(() => {}); }, []);

  async function createOrg() {
    if (!newInn.trim()) return;
    try {
      const created = await invoke<{ id: number }>("crm_create_organization", { input: { inn: newInn.trim(), name: newOrgName.trim() || null } });
      setNewInn(""); setNewOrgName(""); setCreating(false); await loadList(false); selectOrg(created.id);
    } catch (e) { await dialogs.alert({ title: "Не удалось создать организацию", message: String(e), tone: "error" }); }
  }
  async function createContact() {
    if (!newEmail.trim()) return;
    try {
      const created = await invoke<{ id: number }>("crm_create_contact", { input: { emails: [newEmail.trim()], name: newContactName.trim() || null } });
      setNewEmail(""); setNewContactName(""); setCreating(false); await loadList(false); setContactFromOrg(null); setSelectedContactId(created.id);
    } catch (e) { await dialogs.alert({ title: "Не удалось создать контакт", message: String(e), tone: "error" }); }
  }
  const onSelectMail = useCallback((e: Email) => setPreviewMail(e), []);

  const settingsTabs = ([["review", "Проверка", ListChecks], ["dupes", "Дубли", GitMerge], ["rules", "Правила", Settings2]] as const);
  return <section aria-label="CRM" className="relative flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[var(--surface)] text-[var(--text)]">
      <header className="flex h-11 shrink-0 items-center gap-2 border-b border-[var(--border)] px-3">
        <Building2 size={16} className="text-[var(--accent)]" />
        <h2 className="text-sm font-semibold">Клиенты</h2>
        <button title="Настройки CRM" aria-label="Настройки CRM" aria-expanded={settingsOpen} onClick={() => setSettingsOpen(v => !v)} className={`ml-auto flex items-center gap-1 rounded px-2 py-1 text-xs ${settingsOpen ? "bg-[var(--selected)] text-[var(--text)]" : "text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Settings2 size={14} />Настройки CRM</button>
        <button title="Обновить" aria-label="Обновить" onClick={() => { if (tab === "orgs" || tab === "contacts") void loadList(false); else if (tab === "review") setTab("review"); }} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><RefreshCw size={15} className={loading ? "animate-spin" : ""} /></button>
      </header>
      {settingsOpen && <div role="tablist" aria-label="Настройки CRM" className="flex shrink-0 flex-wrap items-center gap-1 border-b border-[var(--border)] px-2 py-1 text-xs">
        {settingsTabs.map(([id, label, Icon]) => <button key={id} type="button" role="tab" aria-selected={tab === id} onClick={() => { setTab(id); setCreating(false); selectOrg(null); setSelectedContactId(null); setContactFromOrg(null); }} className={`flex items-center gap-1.5 rounded px-2 py-1 ${tab === id ? "bg-[var(--selected)] text-[var(--text)]" : "text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}><Icon size={13} />{label}</button>)}
      </div>}
      <nav role="tablist" aria-label="Разделы CRM" className="flex shrink-0 overflow-x-auto border-b border-[var(--border)] px-2 text-xs">
        {([["orgs", "Организации", Building2], ["contacts", "Контакты", Contact]] as const).map(([id, label, Icon]) => <button key={id} type="button" role="tab" aria-selected={tab === id} onClick={() => { setTab(id); setSort("name"); setCreating(false); selectOrg(null); setSelectedContactId(null); setContactFromOrg(null); }} className={`flex items-center gap-1.5 border-b-2 px-3 py-2 ${tab === id ? "border-[var(--accent)] text-[var(--text)]" : "border-transparent text-[var(--muted)] hover:text-[var(--text)]"}`}><Icon size={13} />{label}</button>)}
      </nav>
      {(tab === "orgs" || tab === "contacts") && <div className="flex flex-wrap items-center gap-2 border-b border-[var(--border)] p-2">
        <input aria-label="Поиск" placeholder="Название, ИНН, email, телефон, город…" value={query} onChange={e => setQuery(e.target.value)} className={`${fld} min-w-44 flex-1`} />
        {tab === "orgs" && <select aria-label="Группа менеджеров" className={fld} value={groupFilter} onChange={e => setGroupFilter(e.target.value)}>{(managers.length?[["","Все организации"],...managers.map(m=>[m.name,m.name]),["none","Без менеджера"]]:CONTACT_GROUPS).map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>}
        <select aria-label="Сортировка" className={fld} value={sort} onChange={e => setSort(e.target.value)}>{(tab==="orgs"?ORG_SORTS:CONTACT_SORTS).map(([v,l])=><option key={v} value={v}>{l}</option>)}</select>
        {tab==="orgs"&&<label className="flex items-center gap-1 text-[11px]" title="Без названия, региона или ответственного"><input type="checkbox" checked={incompleteOnly} onChange={e=>setIncompleteOnly(e.target.checked)}/>Неполные карточки</label>}
        <label className="flex items-center gap-1 text-[11px]"><input type="checkbox" checked={archived} onChange={e => setArchived(e.target.checked)} />Архив</label>
        <button type="button" className={btn} onClick={() => setCreating(v => !v)}><Plus size={13}/>{creating ? "Отмена" : "Добавить"}</button>
        {creating && (tab === "orgs" ? <><input aria-label="ИНН" inputMode="numeric" placeholder="ИНН" value={newInn} onChange={e => setNewInn(e.target.value.replace(/\D/g, "").slice(0, 12))} className={`${fld} w-28`} /><input aria-label="Название организации" placeholder="Название" value={newOrgName} onChange={e => setNewOrgName(e.target.value)} className={`${fld} w-36`} /><button title="Создать организацию" aria-label="Создать организацию" className={btn} onClick={() => void createOrg()} disabled={![10, 12].includes(newInn.length)}><Plus size={13} /></button></> : <><input aria-label="Email контакта" placeholder="Email" value={newEmail} onChange={e => setNewEmail(e.target.value)} className={`${fld} w-44`} /><input aria-label="Имя контакта" placeholder="Имя" value={newContactName} onChange={e => setNewContactName(e.target.value)} className={`${fld} w-32`} /><button title="Создать контакт" aria-label="Создать контакт" className={btn} onClick={() => void createContact()} disabled={!newEmail.includes("@")}><Plus size={13} /></button></>)}
      </div>}
      {error && <ErrorLine error={error} />}
      <div className="flex min-h-0 flex-1 flex-col">
        {tab === "orgs" && <div className="flex min-h-0 flex-1">
          <OrgList items={orgs} total={orgTotal} loading={loading} selected={selectedOrgId} onSelect={selectOrg} onMore={()=>void loadList(true)} hasMore={orgNext!=null} sort={sort} onSort={setSort} colors={managerColors}/>
          {selectedOrgId && <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            <OrgDetailPanel key={selectedOrgId} id={selectedOrgId} sub={orgSub} setSub={setOrgSub} managers={managers} accounts={accounts} convert={convertFn} onBack={() => { selectOrg(null); void loadList(false); }} onOpenContact={id => { setContactFromOrg(selectedOrgId); setTab("contacts"); setSelectedContactId(id); }} onSelectEmail={onSelectMail} onOpenMail={onOpenMail} onOpenDocument={onOpenDocument} onOpenControl={onOpenControl} onCreateTask={onCreateTask} onChanged={() => void loadList(false)} onError={setError} />
          </div>}
        </div>}
        {tab === "contacts" && <div className="flex min-h-0 flex-1">
          <div className={`${selectedContactId ? "flex w-[min(360px,42%)] shrink-0 flex-col border-r border-[var(--border)]" : "flex flex-1 flex-col"} min-h-0 overflow-y-auto text-xs`}>
            <div className="flex items-center justify-between px-3 py-1.5 text-[10px] text-[var(--muted)]"><span>Всего: {contactTotal}</span>{loading && <span>Загрузка…</span>}</div>
            <table className="w-full text-left"><thead className="sticky top-0 bg-[var(--surface)] text-[10px] uppercase text-[var(--muted)]"><tr><th className="px-3 py-1.5">Контакт</th><th className="px-2 py-1.5 whitespace-nowrap">Организация</th><th className="px-2 py-1.5 whitespace-nowrap">Email</th><th className="px-2 py-1.5 whitespace-nowrap">Телефон</th></tr></thead><tbody>
              {contacts.map(c => {
                const personName = c.name || [c.lastName, c.firstName, c.middleName].filter(Boolean).join(" ");
                const title = personName || c.email;
                return <tr key={c.id} onClick={() => {setContactFromOrg(null);setSelectedContactId(c.id);}} className={`cursor-pointer border-t border-[var(--border)] hover:bg-[var(--hover)] ${selectedContactId === c.id ? "bg-[var(--selected)]" : ""}`}>
                  <td className="max-w-0 px-3 py-1.5"><div className="truncate font-medium" title={title}>{title}{c.archivedAt ? " · архив" : ""}</div>{c.position && <div className="truncate text-[10px] text-[var(--muted)]">{c.position}</div>}</td>
                  <td className="max-w-0 truncate px-2 py-1.5">{c.organizationName || ""}</td>
                  <td className="max-w-0 truncate px-2 py-1.5">{c.email}</td>
                  <td className="whitespace-nowrap px-2 py-1.5">{c.phone || ""}</td>
                </tr>;
              })}
              {!contacts.length && !loading && <tr><td colSpan={4} className="p-6 text-center text-[var(--muted)]">Контактов пока нет</td></tr>}
            </tbody></table>
            {contactNext != null && <button type="button" className="w-full border-t border-[var(--border)] p-2 text-xs text-[var(--accent)] hover:bg-[var(--hover)]" disabled={loading} onClick={() => void loadList(true)}>Загрузить ещё</button>}
          </div>
          {selectedContactId && <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            <ContactDetailPanel key={selectedContactId} id={selectedContactId} backToOrg={contactFromOrg!==null} accounts={accounts} convert={convertFn} onBack={() => { setSelectedContactId(null); if(contactFromOrg!==null){selectOrg(contactFromOrg);setContactFromOrg(null);setTab("orgs");}else void loadList(false); }} onOpenOrg={id => { setContactFromOrg(null);setTab("orgs"); selectOrg(id); }} onSelectEmail={onSelectMail} onChanged={() => void loadList(false)} onError={setError} />
          </div>}
        </div>}
        {tab === "review" && <ReviewTab onError={setError} />}
        {tab === "dupes" && <DupesTab onError={setError} />}
        {tab === "rules" && <RulesTab workManagerIds={workManagerIds} onSaveWorkManagerIds={onSaveWorkManagerIds} onError={setError} managerColors={managerColors} onSaveManagerColors={onSaveManagerColors} />}
      </div>
      {previewMail && <MailPreview email={previewMail} accounts={accounts} onClose={() => setPreviewMail(null)} onOpen={() => { onSelectEmail?.(previewMail); }} />}
    </section>;
}
