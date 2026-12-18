"use client";
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Building2, Contact, GitMerge, ListChecks, Settings2, X, RefreshCw, Plus, Check, Ban, Trash2, Search, ExternalLink, Pencil, Archive, Copy, ChevronLeft, History, UserCog, Play, Pause, ScanSearch, AlertTriangle } from "lucide-react";
import { useDialogs } from "./Dialogs";
import { useMailPages } from "../useMailPages";
import type { Page, InboxCursor } from "../mailPages";
import type { Email } from "./EmailList";

type Tab = "orgs" | "contacts" | "review" | "dupes" | "rules";
type Acc = { host: string; port: number; login: string };

type Org = { id: number; inn: string; kpp?: string | null; ogrn?: string | null; name: string | null; shortName?: string | null; city?: string | null; region?: string | null; managerName?: string | null; contactsCount?: number; messagesCount?: number; updatedAt?: number; archivedAt?: number | null };
type Contact = { id: number; email: string; name: string | null; firstName?: string | null; lastName?: string | null; middleName?: string | null; position: string | null; phone?: string | null; organizationName?: string | null; lastInteractionAt?: number | null; updatedAt?: number; archivedAt?: number | null };
type Proposal = { id: number; kind: string; email?: string | null; name?: string | null; firstName?: string | null; lastName?: string | null; middleName?: string | null; inn: string; kpp: string; ogrn?: string | null; company?: string | null; position?: string | null; phone?: string | null; region?: string | null; city?: string | null; address?: string | null; website?: string | null; domain?: string | null; confidence: number; samples: number; source: string; status: string };
type ReviewItem = { id: number; kind: string; email?: string | null; inn?: string | null; kpp?: string | null; organizationId?: number | null; organizationName?: string | null; contactId?: number | null; contactName?: string | null; confidence: number; status: string; payload?: Record<string, unknown>; createdAt?: number };
type DuplicateEntity = { id: number; title: string; subtitle: string; inn?: string | null; kpp?: string | null; ogrn?: string | null; email?: string | null; phones?: string[]; city?: string | null; region?: string | null };
type DuplicatePair = { kind: string; score: number; reasons: string[]; left: DuplicateEntity; right: DuplicateEntity };
type MergeConflict = { field: string; label: string; sourceValue: string | null; targetValue: string | null };
type MergePreview = { kind: string; source: Record<string, unknown>; target: Record<string, unknown>; conflicts: MergeConflict[]; links: Record<string, number>; warnings: string[] };
type Status = { totalMessages: number; totalLocal: number; pendingMessages: number; pendingLocal: number; doneMessages: number; doneLocal: number; failedMessages: number; failedLocal: number; pendingProposalsContacts: number; pendingProposalsOrganizations: number; pendingReview: number; paused: boolean; algorithmVersion: number };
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
const btn = "inline-flex items-center justify-center gap-1 rounded border border-[var(--border)] px-2 py-1 text-xs hover:bg-[var(--hover)] disabled:opacity-40";
const primary = "inline-flex items-center justify-center gap-1 rounded bg-[var(--accent)] px-2.5 py-1.5 text-xs text-[var(--on-accent)] hover:bg-[var(--accent-hover)] disabled:opacity-40";
const fmtTime = (v?: number | null) => v ? new Date(v * 1000).toLocaleString("ru-RU", { day: "2-digit", month: "2-digit", year: "numeric", hour: "2-digit", minute: "2-digit" }) : "";
const cleanLines = (s: string) => s.split(/\r?\n/).map(v => v.trim()).filter(Boolean);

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
        <span className="flex items-center gap-2 text-[11px] text-[var(--muted)]"><span>{e.date}</span><span className="truncate">{e.sender}</span></span>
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
  const [fields, setFields] = useState<string[]>(["name", "shortName", "kpp", "ogrn", "legalAddress", "region", "city", "federalDistrict", "website"]);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState("");
  const fieldLabels: [string, keyof DadataSuggestion][] = [["Наименование", "name"], ["Краткое наименование", "shortName"], ["КПП", "kpp"], ["ОГРН", "ogrn"], ["Юридический адрес", "address"], ["Регион", "region"], ["Город", "city"], ["Федеральный округ", "federalDistrict"], ["Сайт", "website"]];
  const fieldKey: Record<string, keyof DadataSuggestion> = { name: "name", shortName: "shortName", kpp: "kpp", ogrn: "ogrn", legalAddress: "address", region: "region", city: "city", federalDistrict: "federalDistrict", website: "website" };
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
      <input aria-label="Запрос DaData" placeholder="ИНН, ОГРН или название" className={`${fld} min-w-40 flex-1`} value={query} onChange={e => setQuery(e.target.value)} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); void search(); } }} />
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

function OrgDetailPanel({ id, managers, accounts, convert, onBack, onOpenContact, onSelectEmail, onChanged, onError }: { id: number; managers: Manager[]; accounts: Acc[]; convert: (header: unknown, login: string) => Email; onBack: () => void; onOpenContact: (id: number) => void; onSelectEmail?: (e: Email) => void; onChanged: () => void; onError: (s: string) => void }) {
  const dialogs = useDialogs();
  const [detail, setDetail] = useState<OrgDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [sub, setSub] = useState<"data" | "history" | "notes">("data");
  const [editing, setEditing] = useState(false);
  const [form, setForm] = useState<OrgInput>({ inn: "" });
  const [phonesText, setPhonesText] = useState("");
  const [emailsText, setEmailsText] = useState("");
  const [domainsText, setDomainsText] = useState("");
  const [branch, setBranch] = useState({ kpp: "", name: "", address: "", region: "", city: "" });
  const [saving, setSaving] = useState(false);
  const [note, setNote] = useState("");
  const load = useCallback(async () => {
    setLoading(true);
    try {
      const d = await invoke<OrgDetail>("crm_organization_detail", { id });
      setDetail(d); setNote(d.notes || "");
      setForm({ inn: d.inn, name: d.name, shortName: d.shortName, kpp: d.kpp, ogrn: d.ogrn, legalAddress: d.legalAddress, actualAddress: d.actualAddress, region: d.region, city: d.city, federalDistrict: d.federalDistrict, website: d.website, serviceRegion: d.serviceRegion, notes: d.notes, managerId: d.manager?.id ?? null });
      setPhonesText(d.phones.map(p => p.phone).join("\n")); setEmailsText(d.emails.join("\n")); setDomainsText(d.domains.join("\n"));
    } catch (e) { onError(String(e)); } finally { setLoading(false); }
  }, [id, onError]);
  useEffect(() => { void load(); setEditing(false); setSub("data"); }, [load]);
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
  async function toggleExcluded() {
    try { await invoke("crm_set_assignment_exclusion", { organizationId: detail!.id, excluded: !detail!.excludedFromAssignment, reason: detail!.excludedFromAssignment ? null : "Ручное исключение" }); await load(); onChanged(); }
    catch (e) { onError(String(e)); }
  }
  async function archive(archived: boolean) {
    if (archived && !await dialogs.confirm({ title: "Архивировать организацию?", message: "Карточка будет скрыта из активного списка, связи и история сохранятся.", confirmLabel: "Архивировать", danger: true })) return;
    try { await invoke("crm_archive_organization", { id: detail!.id, archived }); await load(); onChanged(); }
    catch (e) { onError(String(e)); }
  }
  async function addBranch() {
    if (!branch.name.trim() && !branch.kpp.trim()) return;
    try { await invoke("crm_save_branch", { input: { organizationId: detail!.id, kpp: branch.kpp.trim() || null, name: branch.name.trim() || null, address: branch.address.trim() || null, region: branch.region.trim() || null, city: branch.city.trim() || null } }); setBranch({ kpp: "", name: "", address: "", region: "", city: "" }); await load(); }
    catch (e) { await dialogs.alert({ title: "Не удалось добавить филиал", message: String(e), tone: "error" }); }
  }
  async function deleteBranch(bid: number) {
    if (!await dialogs.confirm({ title: "Удалить филиал?", message: "Запись филиала будет удалена.", confirmLabel: "Удалить", danger: true })) return;
    try { await invoke("crm_delete_branch", { id: bid }); await load(); } catch (e) { onError(String(e)); }
  }
  const display = detail.name || detail.shortName || `ИНН ${detail.inn}`;
  return <div className="flex h-full min-h-0 flex-col">
    <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border)] px-3 py-2">
      <button type="button" className={btn} onClick={onBack}><ChevronLeft size={13} />К списку</button>
      <div className="min-w-0 flex-1"><div className="truncate text-sm font-semibold">{display}</div><div className="text-[11px] text-[var(--muted)]">ИНН {detail.inn}{detail.kpp ? ` · КПП ${detail.kpp}` : ""}{detail.archivedAt ? " · в архиве" : ""}</div></div>
      <button type="button" title="Редактировать" aria-label="Редактировать организацию" className={btn} onClick={() => setEditing(v => !v)}><Pencil size={13} />{editing ? "Закрыть" : "Изменить"}</button>
      <button type="button" title={detail.archivedAt ? "Вернуть из архива" : "Архивировать"} aria-label={detail.archivedAt ? "Вернуть из архива" : "Архивировать"} className={btn} onClick={() => void archive(!detail.archivedAt)}><Archive size={13} /></button>
    </div>
    <div role="tablist" aria-label="Разделы организации" className="flex shrink-0 border-b border-[var(--border)] px-2 text-xs">
      {(["data", "history", "notes"] as const).map(id2 => <button key={id2} type="button" role="tab" aria-selected={sub === id2} onClick={() => setSub(id2)} className={`border-b-2 px-3 py-2 ${sub === id2 ? "border-[var(--accent)] text-[var(--text)]" : "border-transparent text-[var(--muted)] hover:text-[var(--text)]"}`}>{id2 === "data" ? "Данные" : id2 === "history" ? "История" : "Заметки"}</button>)}
    </div>
    <div className="min-h-0 flex-1 overflow-y-auto p-3 text-xs">
      {sub === "history" && <HistoryBox kind="organization" id={detail.id} accounts={accounts} convert={convert} onSelectEmail={onSelectEmail} />}
      {sub === "notes" && <NotesBox entityType="organization" entityId={detail.id} notes={detail.noteItems} onChange={() => void load()} error={onError} />}
      {sub === "data" && (editing ? <div className="space-y-2">
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          {([["ИНН", "inn"], ["Наименование", "name"], ["Краткое наименование", "shortName"], ["КПП", "kpp"], ["ОГРН", "ogrn"], ["Юридический адрес", "legalAddress"], ["Фактический адрес", "actualAddress"], ["Регион", "region"], ["Город", "city"], ["Федеральный округ", "federalDistrict"], ["Сайт", "website"], ["Регион обслуживания", "serviceRegion"]] as const).map(([label, key]) => <label key={key} className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">{label}</span><input className={`${fld} w-full`} value={String(form[key] ?? "")} disabled={key === "inn"} onChange={e => setForm(f => ({ ...f, [key]: e.target.value }))} /></label>)}
        </div>
        <label className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">Телефоны (по одному в строке)</span><textarea rows={2} className={area} value={phonesText} onChange={e => setPhonesText(e.target.value)} /></label>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <label className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">Email (по одному в строке)</span><textarea rows={2} className={area} value={emailsText} onChange={e => setEmailsText(e.target.value)} /></label>
          <label className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">Домены (по одному в строке)</span><textarea rows={2} className={area} value={domainsText} onChange={e => setDomainsText(e.target.value)} /></label>
        </div>
        <label className="block space-y-1"><span className="text-[11px] text-[var(--muted)]">Заметка</span><textarea rows={2} className={area} value={form.notes ?? ""} onChange={e => setForm(f => ({ ...f, notes: e.target.value }))} /></label>
        <button type="button" className={primary} disabled={saving} onClick={() => void save()}>{saving ? "Сохранение…" : "Сохранить изменения"}</button>
      </div> : <div className="space-y-3">
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <div><div className="text-[11px] text-[var(--muted)]">Реквизиты</div><div className="mt-1 space-y-1"><div className="flex items-center gap-1">ИНН: <span className="font-mono">{detail.inn}</span><CopyBtn value={detail.inn} label="ИНН" /></div>{detail.kpp && <div>КПП: <span className="font-mono">{detail.kpp}</span></div>}{detail.ogrn && <div>ОГРН: <span className="font-mono">{detail.ogrn}</span></div>}{detail.legalAddress && <div className="text-[var(--muted)]">{detail.legalAddress}</div>}{detail.actualAddress && detail.actualAddress !== detail.legalAddress && <div className="text-[var(--muted)]">Факт.: {detail.actualAddress}</div>}</div></div>
          <div><div className="text-[11px] text-[var(--muted)]">Ответственный и регион</div><div className="mt-1 space-y-1.5">
            <select aria-label="Ответственный менеджер" className={`${fld} w-full`} value={detail.manager?.id ?? ""} onChange={e => void setManager(e.target.value ? Number(e.target.value) : null)}><option value="">Не назначен</option>{managers.filter(m => m.active || m.id === detail.manager?.id).map(m => <option key={m.id} value={m.id}>{m.name}</option>)}</select>
            <div>{[detail.region, detail.city, detail.federalDistrict].filter(Boolean).join(", ") || "Регион не указан"}</div>
            <label className="flex items-center gap-1.5 text-[11px]"><input type="checkbox" checked={detail.excludedFromAssignment} onChange={() => void toggleExcluded()} />Исключить из автоматических правил</label>
            {detail.website && <div className="break-all text-[var(--muted)]">{detail.website}</div>}
          </div></div>
        </div>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <div><div className="text-[11px] text-[var(--muted)]">Телефоны</div>{detail.phones.length ? detail.phones.map(p => <div key={p.id} className="flex items-center gap-1"><span>{p.phone}</span><CopyBtn value={p.phone} label="телефон" /></div>) : <span className="text-[var(--muted)]">—</span>}</div>
          <div><div className="text-[11px] text-[var(--muted)]">Email и домены</div>{detail.emails.map(e => <div key={e} className="flex items-center gap-1"><span className="min-w-0 break-all">{e}</span><CopyBtn value={e} label="email" /></div>)}{detail.domains.map(d => <div key={d} className="text-[var(--muted)]">{d}</div>)}{!detail.emails.length && !detail.domains.length && <span className="text-[var(--muted)]">—</span>}</div>
        </div>
        <div><div className="mb-1 text-[11px] text-[var(--muted)]">Сотрудники и контакты ({detail.contacts.length})</div>{detail.contacts.map(c => <button type="button" key={c.id} onClick={() => onOpenContact(c.id)} className="flex w-full items-center gap-2 border-t border-[var(--border)] py-1.5 text-left hover:bg-[var(--hover)]"><span className="min-w-0 flex-1"><span className="block truncate font-medium">{c.name || c.email}</span><span className="block truncate text-[10px] text-[var(--muted)]">{c.position ? `${c.position} · ` : ""}{c.email}</span></span></button>)}{!detail.contacts.length && <p className="text-[var(--muted)]">Сотрудники пока не привязаны.</p>}</div>
        <div><div className="mb-1 text-[11px] text-[var(--muted)]">Филиалы ({detail.branches.length})</div>{detail.branches.map(b => <div key={b.id} className="flex items-center gap-2 border-t border-[var(--border)] py-1"><span className="min-w-0 flex-1 truncate">{[b.name, b.kpp && `КПП ${b.kpp}`, b.address, b.city].filter(Boolean).join(" · ")}</span><button type="button" title="Удалить филиал" aria-label="Удалить филиал" className="rounded p-1 text-[var(--error)] hover:bg-[var(--hover)]" onClick={() => void deleteBranch(b.id)}><Trash2 size={12} /></button></div>)}<div className="mt-1 grid grid-cols-2 gap-1 sm:grid-cols-5"><input aria-label="КПП филиала" placeholder="КПП" className={fld} value={branch.kpp} onChange={e => setBranch(b => ({ ...b, kpp: e.target.value.replace(/\D/g, "").slice(0, 9) }))} /><input aria-label="Название филиала" placeholder="Название" className={fld} value={branch.name} onChange={e => setBranch(b => ({ ...b, name: e.target.value }))} /><input aria-label="Адрес филиала" placeholder="Адрес" className={fld} value={branch.address} onChange={e => setBranch(b => ({ ...b, address: e.target.value }))} /><input aria-label="Город филиала" placeholder="Город" className={fld} value={branch.city} onChange={e => setBranch(b => ({ ...b, city: e.target.value }))} /><button type="button" className={btn} onClick={() => void addBranch()} disabled={!branch.kpp && !branch.name.trim()}><Plus size={12} />Филиал</button></div></div>
        {detail.notes && <div><div className="text-[11px] text-[var(--muted)]">Заметка</div><p className="whitespace-pre-wrap break-words">{detail.notes}</p></div>}
        <DaDataBox org={detail} onApplied={d => { setDetail(d); onChanged(); }} onError={onError} />
      </div>)}
    </div>
  </div>;
}

function ContactDetailPanel({ id, accounts, convert, onBack, onOpenOrg, onSelectEmail, onChanged, onError }: { id: number; accounts: Acc[]; convert: (header: unknown, login: string) => Email; onBack: () => void; onOpenOrg: (id: number) => void; onSelectEmail?: (e: Email) => void; onChanged: () => void; onError: (s: string) => void }) {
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
  return <div className="flex h-full min-h-0 flex-col">
    <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border)] px-3 py-2">
      <button type="button" className={btn} onClick={onBack}><ChevronLeft size={13} />К списку</button>
      <div className="min-w-0 flex-1"><div className="truncate text-sm font-semibold">{display}</div><div className="truncate text-[11px] text-[var(--muted)]">{detail.email}{detail.position ? ` · ${detail.position}` : ""}{detail.archivedAt ? " · в архиве" : ""}</div></div>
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
        <div className="space-y-1">
          <div className="text-[11px] text-[var(--muted)]">Email и телефоны</div>
          {detail.emails.map(e => <div key={e.email} className="flex items-center gap-1"><span className="min-w-0 break-all">{e.email}</span>{e.isPrimary && <span className="rounded bg-[var(--selected)] px-1 text-[10px]">основной</span>}<CopyBtn value={e.email} label="email" /></div>)}
          {detail.phones.map(p => <div key={p.id} className="flex items-center gap-1"><span>{p.phone}</span><CopyBtn value={p.phone} label="телефон" /></div>)}
        </div>
        <div><div className="mb-1 text-[11px] text-[var(--muted)]">Организации</div>{detail.organizations.map(o => <div key={o.id} className="flex items-center gap-1 border-t border-[var(--border)] py-1.5"><button type="button" onClick={() => onOpenOrg(o.id)} className="min-w-0 flex-1 truncate text-left hover:underline">{o.name || `ИНН ${o.inn}`} · <span className="font-mono">{o.inn}</span></button><button type="button" title="Отвязать организацию" aria-label="Отвязать организацию" className="rounded p-1 text-[var(--error)] hover:bg-[var(--hover)]" onClick={() => void unlinkOrg(o.id)}><X size={12} /></button></div>)}</div>
        <div className="space-y-1"><div className="text-[11px] text-[var(--muted)]">Привязать организацию</div><div className="flex gap-1"><input aria-label="Поиск организации" placeholder="Название или ИНН" className={`${fld} min-w-0 flex-1`} value={orgQuery} onChange={e => setOrgQuery(e.target.value)} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); void searchOrgs(); } }} /><button type="button" className={btn} onClick={() => void searchOrgs()}><Search size={12} />Найти</button></div>{orgResults.map(o => <button type="button" key={o.id} className="block w-full border-t border-[var(--border)] py-1 text-left hover:bg-[var(--hover)]" onClick={() => void linkOrg(o.id)}><span className="font-medium">{o.name || `ИНН ${o.inn}`}</span><span className="ml-1 font-mono text-[10px] text-[var(--muted)]">{o.inn}</span></button>)}</div>
        {detail.notes && <div><div className="text-[11px] text-[var(--muted)]">Заметка</div><p className="whitespace-pre-wrap break-words">{detail.notes}</p></div>}
      </div>)}
    </div>
  </div>;
}

function ReviewTab({ onError }: { onError: (s: string) => void }) {
  const dialogs = useDialogs();
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [review, setReview] = useState<ReviewItem[]>([]);
  const [status, setStatus] = useState<Status | null>(null);
  const [loading, setLoading] = useState(false);
  const seq = useRef(0);
  const [kindFilter, setKindFilter] = useState("");
  const load = useCallback(async () => {
    const my = ++seq.current; setLoading(true);
    try {
      const [p, r, s] = await Promise.all([
        invoke<Proposal[]>("crm_list_proposals", { kind: null, status: "pending" }),
        invoke<ReviewItem[]>("crm_list_review_items", { kind: kindFilter || null, status: "pending", limit: 200 }),
        invoke<Status>("crm_extraction_status"),
      ]);
      if (my !== seq.current) return;
      setProposals(p); setReview(r); setStatus(s);
    } catch (e) { if (my === seq.current) onError(String(e)); }
    finally { if (my === seq.current) setLoading(false); }
  }, [kindFilter, onError]);
  useEffect(() => { void load(); }, [load]);
  async function decide(id: number, accept: boolean) {
    try { await invoke("crm_confirm_proposal", { id, accept }); await load(); } catch (e) { onError(String(e)); }
  }
  async function resolve(item: ReviewItem, action: "confirm" | "reject", organizationId?: number) {
    if (action === "confirm") {
      let orgId = organizationId ?? item.organizationId ?? null;
      if (!orgId && (item.kind === "ambiguous_domain" || item.kind === "ambiguous_organization" || item.kind === "branch_candidate" || item.kind === "contact_organization")) {
        const input = await dialogs.promptText({ title: "Укажите организацию", message: `Подтверждение: ${item.email || item.inn || item.kind}. Введите ID организации или оставьте пустым для создания по данным письма.`, label: "ID организации", inputType: "text" });
        if (input === null) return;
        if (input.trim()) orgId = Number(input.trim()) || null;
      }
      try { await invoke("crm_resolve_review_item", { id: item.id, action, organizationId: orgId, contactId: item.contactId ?? null }); await load(); }
      catch (e) { await dialogs.alert({ title: "Не удалось подтвердить элемент", message: String(e), tone: "error" }); }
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
  async function rejectAll() {
    if (!await dialogs.confirm({ title: "Отклонить все ожидающие предложения?", message: "Автоматически созданные данные не будут созданы. Уже существующие карточки не изменятся.", confirmLabel: "Отклонить", danger: true })) return;
    for (const p of proposals) await invoke("crm_confirm_proposal", { id: p.id, accept: false }).catch(() => {});
    await load();
  }
  return <div className="min-h-0 flex-1 overflow-y-auto p-3 text-xs space-y-3">
    {status && <div className="flex flex-wrap items-center gap-2 rounded border border-[var(--border)] p-2">
      <span>Очередь: {status.pendingMessages} писем / {status.pendingLocal} локальных</span>
      <span className="text-[var(--muted)]">Готово: {status.doneMessages + status.doneLocal} · Ошибки: {status.failedMessages + status.failedLocal}</span>
      <span>Предложения: {status.pendingProposalsContacts} контактов, {status.pendingProposalsOrganizations} организаций</span>
      <span>Проверка: {status.pendingReview}</span>
      <button type="button" className={btn} onClick={() => void togglePause()}>{status.paused ? <><Play size={12} />Продолжить</> : <><Pause size={12} />Пауза</>}</button>
      <button type="button" className={btn} disabled={status.paused} onClick={() => void processBatch()}>Обработать пакет</button>
      <button type="button" className={btn} onClick={() => void load()}><RefreshCw size={12} className={loading ? "animate-spin" : ""} /></button>
      <button type="button" className={btn} onClick={() => void rejectAll()} disabled={!proposals.length}>Отклонить все предложения</button>
    </div>}
    <section>
      <h3 className="mb-1 text-[11px] font-semibold uppercase text-[var(--muted)]">Требующие проверки ({review.length})</h3>
      <div className="mb-2 flex items-center gap-2"><select aria-label="Тип проверки" className={fld} value={kindFilter} onChange={e => setKindFilter(e.target.value)}><option value="">Все типы</option>{["ambiguous_domain", "ambiguous_organization", "contact_organization", "role_address", "branch_candidate", "new_contact", "new_organization", "existing_organization", "move_rejected"].map(k => <option key={k} value={k}>{k}</option>)}</select></div>
      {review.map(item => <div key={item.id} className="mb-1 flex flex-wrap items-center gap-2 rounded border border-[var(--border)] p-2">
        <span className="rounded bg-[var(--selected)] px-1.5 py-0.5 text-[10px]">{item.kind}</span>
        <div className="min-w-0 flex-1"><div className="truncate font-medium">{item.email || item.inn || item.contactName || `#${item.id}`}</div><div className="truncate text-[var(--muted)]">{[item.organizationName, item.kpp && `КПП ${item.kpp}`, item.contactName, item.payload && typeof item.payload.company === "string" ? String(item.payload.company) : ""].filter(Boolean).join(" · ") || (item.payload ? JSON.stringify(item.payload).slice(0, 120) : "")}</div></div>
        <span className="text-[10px] text-[var(--muted)]">{Math.round(item.confidence * 100)}%</span>
        <button type="button" className={btn} onClick={() => void resolve(item, "confirm")}><Check size={12} />Подтвердить</button>
        <button type="button" className={btn} onClick={() => void resolve(item, "reject")}><Ban size={12} />Отклонить</button>
      </div>)}
      {!review.length && <p className="rounded border border-dashed border-[var(--border)] p-4 text-center text-[var(--muted)]">Нет элементов, требующих проверки</p>}
    </section>
    <section>
      <h3 className="mb-1 text-[11px] font-semibold uppercase text-[var(--muted)]">Предложения по данным ({proposals.length})</h3>
      <p className="mb-2 text-[var(--muted)]">Массовое создание не выполняется автоматически: подтвердите каждое предложение отдельно.</p>
      {proposals.map(p => <div key={p.id} className="mb-1 flex items-center gap-2 rounded border border-[var(--border)] p-2">
        <span className="rounded bg-[var(--selected)] px-1.5 py-0.5 text-[10px]">{p.kind === "contact" ? "Контакт" : "Организация"}</span>
        <div className="min-w-0 flex-1"><div className="truncate font-medium">{p.kind === "contact" ? (p.name || p.email) : (p.company || `ИНН ${p.inn}`)}</div><div className="truncate text-[var(--muted)]">{p.kind === "contact" ? [p.email, p.phone, p.position].filter(Boolean).join(" · ") : [`ИНН ${p.inn}`, p.kpp && `КПП ${p.kpp}`, p.city, p.region].filter(Boolean).join(" · ")}</div></div>
        <span className="text-[10px] text-[var(--muted)]">{Math.round(p.confidence * 100)}% · {p.samples}</span>
        <button type="button" title="Подтвердить" aria-label="Подтвердить предложение" className={btn} onClick={() => void decide(p.id, true)}><Check size={13} /></button>
        <button type="button" title="Отклонить" aria-label="Отклонить предложение" className={btn} onClick={() => void decide(p.id, false)}><Ban size={13} /></button>
      </div>)}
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

function RulesTab({ onError }: { onError: (s: string) => void }) {
  const dialogs = useDialogs();
  const [managers, setManagers] = useState<Manager[]>([]);
  const [rules, setRules] = useState<Rule[]>([]);
  const [orgs, setOrgs] = useState<Org[]>([]);
  const [loading, setLoading] = useState(false);
  const [mForm, setMForm] = useState({ id: 0, name: "", email: "", phone: "", note: "", active: true });
  const [rForm, setRForm] = useState<{ id: number; name: string; enabled: boolean; priority: number; kind: "organization" | "territory"; organizationId: number | null; region: string; federalDistrict: string; city: string; managerId: number; autoMove: boolean; targetFolder: string }>({ id: 0, name: "", enabled: true, priority: 100, kind: "organization", organizationId: null, region: "", federalDistrict: "", city: "", managerId: 0, autoMove: false, targetFolder: "" });
  const [preview, setPreview] = useState<RulePreview | null>(null);
  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [ms, rs, os] = await Promise.all([
        invoke<Manager[]>("crm_list_managers"),
        invoke<Rule[]>("crm_list_assignment_rules"),
        invoke<{ items: Org[] }>("crm_list_organizations", { filter: { query: null, sort: "name", limit: 200 } }),
      ]);
      setManagers(ms); setRules(rs); setOrgs(os.items);
      setRForm(f => f.managerId ? f : { ...f, managerId: ms.find(m => m.active)?.id ?? 0 });
    } catch (e) { onError(String(e)); } finally { setLoading(false); }
  }, [onError]);
  useEffect(() => { void load(); }, [load]);
  async function saveManager() {
    if (!mForm.name.trim()) return;
    try {
      await invoke("crm_save_manager", { input: { id: mForm.id || null, name: mForm.name.trim(), email: mForm.email.trim() || null, phone: mForm.phone.trim() || null, note: mForm.note.trim(), active: mForm.active } });
      setMForm({ id: 0, name: "", email: "", phone: "", note: "", active: true }); await load();
    } catch (e) { await dialogs.alert({ title: "Не удалось сохранить менеджера", message: String(e), tone: "error" }); }
  }
  async function deleteManager(m: Manager) {
    if (!await dialogs.confirm({ title: "Деактивировать менеджера?", message: `Менеджер «${m.name}» будет отключён. Уже назначенные организации не изменятся.`, confirmLabel: "Деактивировать", danger: true })) return;
    try { await invoke("crm_save_manager", { input: { id: m.id, name: m.name, email: m.email, phone: m.phone, note: m.note, active: false } }); await load(); }
    catch (e) { onError(String(e)); }
  }
  function buildRuleInput(): RuleInput {
    return { id: rForm.id || null, name: rForm.name.trim(), enabled: rForm.enabled, priority: rForm.priority, kind: rForm.kind, organizationId: rForm.kind === "organization" ? rForm.organizationId : null, region: rForm.kind === "territory" ? rForm.region.trim() || null : null, federalDistrict: rForm.kind === "territory" ? rForm.federalDistrict.trim() || null : null, city: rForm.kind === "territory" ? rForm.city.trim() || null : null, managerId: rForm.managerId, autoMove: rForm.autoMove, targetFolder: rForm.autoMove ? (rForm.targetFolder.trim() || null) : null };
  }
  async function saveRule() {
    if (!rForm.name.trim() || !rForm.managerId) return;
    if (rForm.autoMove && !await dialogs.confirm({ title: "Включить автоматическое перемещение?", message: "Правило будет автоматически перемещать только новые письма в указанную папку. Старый архив не будет перемещён без вашего явного подтверждения.", confirmLabel: "Включить MOVE", danger: true })) return;
    try {
      await invoke("crm_save_assignment_rule", { input: buildRuleInput() });
      setPreview(null); await load();
    } catch (e) { await dialogs.alert({ title: "Не удалось сохранить правило", message: String(e), tone: "error" }); }
  }
  async function previewRule() {
    try { setPreview(await invoke<RulePreview>("crm_preview_assignment_rule", { ruleId: rForm.id || null, input: buildRuleInput() })); }
    catch (e) { await dialogs.alert({ title: "Не удалось построить предпросмотр", message: String(e), tone: "error" }); }
  }
  async function applyRule(rule: Rule) {
    if (rule.autoMove && !await dialogs.confirm({ title: "Применить правило и включить MOVE?", message: `Правило «${rule.name}» назначит ответственного и переместит новые письма в папку «${rule.targetFolder ?? ""}». Старые письма не перемещаются.`, confirmLabel: "Применить", danger: true })) return;
    try { const s = await invoke<{ assignments: number }>("crm_apply_assignment_rule", { ruleId: rule.id }); dialogs.notify(`Обработано писем: ${s.assignments}`, "success"); await load(); }
    catch (e) { await dialogs.alert({ title: "Не удалось применить правило", message: String(e), tone: "error" }); }
  }
  async function deleteRule(r: Rule) {
    if (!await dialogs.confirm({ title: "Удалить правило?", message: `Правило «${r.name}» будет удалено. Назначения, созданные ранее, сохранятся.`, confirmLabel: "Удалить", danger: true })) return;
    try { await invoke("crm_delete_assignment_rule", { id: r.id }); await load(); } catch (e) { onError(String(e)); }
  }
  return <div className="min-h-0 flex-1 overflow-y-auto p-3 text-xs space-y-4">
    <section className="space-y-2">
      <h3 className="text-[11px] font-semibold uppercase text-[var(--muted)]">Ответственные менеджеры ({managers.length})</h3>
      <div className="grid grid-cols-1 gap-1 sm:grid-cols-5">
        <input aria-label="Имя менеджера" placeholder="Имя" className={fld} value={mForm.name} onChange={e => setMForm(f => ({ ...f, name: e.target.value }))} />
        <input aria-label="Email менеджера" placeholder="Email" className={fld} value={mForm.email} onChange={e => setMForm(f => ({ ...f, email: e.target.value }))} />
        <input aria-label="Телефон менеджера" placeholder="Телефон" className={fld} value={mForm.phone} onChange={e => setMForm(f => ({ ...f, phone: e.target.value }))} />
        <input aria-label="Заметка менеджера" placeholder="Заметка" className={fld} value={mForm.note} onChange={e => setMForm(f => ({ ...f, note: e.target.value }))} />
        <button type="button" className={primary} disabled={!mForm.name.trim()} onClick={() => void saveManager()}>{mForm.id ? "Сохранить" : <><Plus size={12} />Менеджер</>}</button>
      </div>
      {managers.map(m => <div key={m.id} className="flex flex-wrap items-center gap-2 rounded border border-[var(--border)] p-2">
        <span className="min-w-0 flex-1 truncate font-medium">{m.name}{!m.active ? " · неактивен" : ""}</span>
        <span className="text-[var(--muted)]">{[m.email, m.phone].filter(Boolean).join(" · ")}</span>
        <button type="button" title="Изменить" aria-label="Изменить менеджера" className={btn} onClick={() => setMForm({ id: m.id, name: m.name, email: m.email || "", phone: m.phone || "", note: m.note, active: m.active })}><Pencil size={12} /></button>
        {m.active && <button type="button" title="Деактивировать" aria-label="Деактивировать менеджера" className={btn} onClick={() => void deleteManager(m)}><Ban size={12} /></button>}
      </div>)}
      {!managers.length && !loading && <p className="text-[var(--muted)]">Менеджеры пока не добавлены.</p>}
    </section>
    <section className="space-y-2">
      <h3 className="text-[11px] font-semibold uppercase text-[var(--muted)]">Правила назначения и территории ({rules.length})</h3>
      <p className="text-[var(--muted)]">Ручное назначение имеет приоритет. Автоматический MOVE выключен по умолчанию и никогда не перемещает старый архив.</p>
      <div className="grid grid-cols-1 gap-1 sm:grid-cols-3">
        <input aria-label="Название правила" placeholder="Название правила" className={fld} value={rForm.name} onChange={e => setRForm(f => ({ ...f, name: e.target.value }))} />
        <select aria-label="Тип правила" className={fld} value={rForm.kind} onChange={e => setRForm(f => ({ ...f, kind: e.target.value as "organization" | "territory" }))}><option value="organization">Организация</option><option value="territory">Территория</option></select>
        <select aria-label="Менеджер правила" className={fld} value={rForm.managerId} onChange={e => setRForm(f => ({ ...f, managerId: Number(e.target.value) }))}><option value={0}>Менеджер…</option>{managers.filter(m => m.active || m.id === rForm.managerId).map(m => <option key={m.id} value={m.id}>{m.name}</option>)}</select>
        {rForm.kind === "organization" ? <select aria-label="Организация правила" className={`${fld} sm:col-span-2`} value={rForm.organizationId ?? ""} onChange={e => setRForm(f => ({ ...f, organizationId: e.target.value ? Number(e.target.value) : null }))}><option value="">Выберите организацию…</option>{orgs.map(o => <option key={o.id} value={o.id}>{o.name || `ИНН ${o.inn}`}</option>)}</select> : <>
          <input aria-label="Регион правила" placeholder="Регион" className={fld} value={rForm.region} onChange={e => setRForm(f => ({ ...f, region: e.target.value }))} />
          <input aria-label="Федеральный округ правила" placeholder="Федеральный округ" className={fld} value={rForm.federalDistrict} onChange={e => setRForm(f => ({ ...f, federalDistrict: e.target.value }))} />
          <input aria-label="Город правила" placeholder="Город" className={fld} value={rForm.city} onChange={e => setRForm(f => ({ ...f, city: e.target.value }))} />
        </>}
        <label className="flex items-center gap-1"><span>Приоритет</span><input type="number" className={`${fld} w-20`} value={rForm.priority} onChange={e => setRForm(f => ({ ...f, priority: Number(e.target.value) || 0 }))} /></label>
        <label className="flex items-center gap-1"><input type="checkbox" checked={rForm.enabled} onChange={e => setRForm(f => ({ ...f, enabled: e.target.checked }))} />Включено</label>
        <label className="flex items-center gap-1"><input type="checkbox" checked={rForm.autoMove} onChange={e => setRForm(f => ({ ...f, autoMove: e.target.checked }))} />Автоматический MOVE</label>
        {rForm.autoMove && <input aria-label="Папка для MOVE" placeholder="Папка для MOVE" className={fld} value={rForm.targetFolder} onChange={e => setRForm(f => ({ ...f, targetFolder: e.target.value }))} />}
      </div>
      <div className="flex flex-wrap gap-1"><button type="button" className={primary} disabled={!rForm.name.trim() || !rForm.managerId || (rForm.kind === "organization" && !rForm.organizationId)} onClick={() => void saveRule()}>{rForm.id ? "Сохранить правило" : "Создать правило"}</button><button type="button" className={btn} onClick={() => void previewRule()}>Предпросмотр</button>{rForm.id > 0 && <button type="button" className={btn} onClick={() => { setRForm({ id: 0, name: "", enabled: true, priority: 100, kind: "organization", organizationId: null, region: "", federalDistrict: "", city: "", managerId: managers.find(m => m.active)?.id ?? 0, autoMove: false, targetFolder: "" }); setPreview(null); }}>Сбросить</button>}</div>
      {preview && <div className="rounded border border-[var(--border)] p-2">
        <div className="font-medium">Предпросмотр: {preview.items.length} организаций, писем {preview.totalMessages}, новых {preview.totalNewMessages}, будет перемещено {preview.wouldMove}</div>
        <div className="mt-1 max-h-40 overflow-y-auto">{preview.items.map(i => <div key={i.organizationId} className="flex gap-2 border-t border-[var(--border)] py-1"><span className="min-w-0 flex-1 truncate">{i.organizationName}</span><span className="text-[var(--muted)]">{i.managerName || "—"} · писем {i.messages}/{i.newMessages}</span></div>)}</div>
      </div>}
      {rules.map(r => <div key={r.id} className="flex flex-wrap items-center gap-2 rounded border border-[var(--border)] p-2">
        <span className="rounded bg-[var(--selected)] px-1.5 py-0.5 text-[10px]">{r.kind === "organization" ? "Организация" : "Территория"}</span>
        <span className="min-w-0 flex-1 truncate font-medium">{r.name}</span>
        <span className="text-[var(--muted)]">{[r.region, r.federalDistrict, r.city].filter(Boolean).join(", ")}</span>
        <span>{r.managerName}</span><span className="text-[var(--muted)]">приоритет {r.priority}{r.autoMove ? ` · MOVE → ${r.targetFolder ?? ""}` : ""}{!r.enabled ? " · выключено" : ""}</span>
        <button type="button" title="Применить" aria-label="Применить правило" className={btn} onClick={() => void applyRule(r)}><Play size={12} /></button>
        <button type="button" title="Изменить" aria-label="Изменить правило" className={btn} onClick={() => { setRForm({ id: r.id, name: r.name, enabled: r.enabled, priority: r.priority, kind: r.kind as "organization" | "territory", organizationId: r.organizationId, region: r.region || "", federalDistrict: r.federalDistrict || "", city: r.city || "", managerId: r.managerId, autoMove: r.autoMove, targetFolder: r.targetFolder || "" }); setPreview(null); }}><Pencil size={12} /></button>
        <button type="button" title="Удалить" aria-label="Удалить правило" className={btn} onClick={() => void deleteRule(r)}><Trash2 size={12} /></button>
      </div>)}
      {!rules.length && !loading && <p className="text-[var(--muted)]">Правила назначения не настроены.</p>}
    </section>
  </div>;
}

export default function CrmWorkspace({ initialTab = "orgs", initialSelectionId = null, accounts = [], convert, onSelectEmail, onClose }: { initialTab?: Tab; initialSelectionId?: number | null; accounts?: Acc[]; convert?: (header: unknown, login: string) => Email; onSelectEmail?: (email: Email) => void; onClose: () => void }) {
  const dialogs = useDialogs();
  const [tab, setTab] = useState<Tab>(initialTab);
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [sort, setSort] = useState("name");
  const [archived, setArchived] = useState(false);
  const [orgs, setOrgs] = useState<Org[]>([]);
  const [contacts, setContacts] = useState<Contact[]>([]);
  const [orgTotal, setOrgTotal] = useState(0);
  const [contactTotal, setContactTotal] = useState(0);
  const [orgNext, setOrgNext] = useState<number | null>(null);
  const [contactNext, setContactNext] = useState<number | null>(null);
  const [selectedOrgId, setSelectedOrgId] = useState<number | null>(initialTab === "orgs" ? initialSelectionId : null);
  const [selectedContactId, setSelectedContactId] = useState<number | null>(initialTab === "contacts" ? initialSelectionId : null);
  const [managers, setManagers] = useState<Manager[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [newInn, setNewInn] = useState(""); const [newOrgName, setNewOrgName] = useState("");
  const [newEmail, setNewEmail] = useState(""); const [newContactName, setNewContactName] = useState("");
  const seq = useRef(0);
  const convertFn = useCallback((header: unknown, login: string): Email => convert ? convert(header, login) : ({ id: 0, account: login, folder: "", sender: "", address: "", subject: "", preview: "", date: "", color: "#888", attachments: [] } as unknown as Email), [convert]);

  useEffect(() => { const t = window.setTimeout(() => setDebouncedQuery(query.trim()), 220); return () => window.clearTimeout(t); }, [query]);
  useEffect(() => { setSelectedOrgId(initialTab === "orgs" ? initialSelectionId : null); setSelectedContactId(initialTab === "contacts" ? initialSelectionId : null); }, [initialTab, initialSelectionId]);

  const loadList = useCallback(async (append = false) => {
    if (tab !== "orgs" && tab !== "contacts") return;
    const my = ++seq.current; setLoading(true); setError("");
    try {
      if (tab === "orgs") {
        const offset = append ? orgNext : 0;
        const res = await invoke<{ items: Org[]; total: number; nextOffset: number | null }>("crm_list_organizations", { filter: { query: debouncedQuery || null, sort, offset: offset ?? 0, limit: 100, archived } });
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
  }, [tab, debouncedQuery, sort, archived, orgNext, contactNext]);
  useEffect(() => { if (tab === "orgs" || tab === "contacts") void loadList(false); /* eslint-disable-next-line react-hooks/exhaustive-deps */ }, [tab, debouncedQuery, sort, archived]);
  useEffect(() => { void invoke<Manager[]>("crm_list_managers").then(setManagers).catch(() => {}); }, []);

  async function createOrg() {
    if (!newInn.trim()) return;
    try {
      const created = await invoke<{ id: number }>("crm_create_organization", { input: { inn: newInn.trim(), name: newOrgName.trim() || null } });
      setNewInn(""); setNewOrgName(""); await loadList(false); setSelectedOrgId(created.id);
    } catch (e) { await dialogs.alert({ title: "Не удалось создать организацию", message: String(e), tone: "error" }); }
  }
  async function createContact() {
    if (!newEmail.trim()) return;
    try {
      const created = await invoke<{ id: number }>("crm_create_contact", { input: { emails: [newEmail.trim()], name: newContactName.trim() || null } });
      setNewEmail(""); setNewContactName(""); await loadList(false); setSelectedContactId(created.id);
    } catch (e) { await dialogs.alert({ title: "Не удалось создать контакт", message: String(e), tone: "error" }); }
  }
  const onSelectMail = useCallback((e: Email) => { onClose(); onSelectEmail?.(e); }, [onClose, onSelectEmail]);

  return <div role="dialog" aria-label="CRM" className="fixed inset-0 z-[90] flex items-center justify-center bg-black/40 p-4" onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
    <section className="flex h-[86vh] w-[min(1120px,96vw)] flex-col overflow-hidden rounded-[var(--radius-lg)] border border-[var(--border)] bg-[var(--surface)] text-[var(--text)] shadow-[var(--elevation)]">
      <header className="flex h-11 shrink-0 items-center gap-2 border-b border-[var(--border)] px-3">
        <Building2 size={16} className="text-[var(--accent)]" />
        <h2 className="text-sm font-semibold">CRM</h2>
        <button title="Обновить" aria-label="Обновить" onClick={() => { if (tab === "orgs" || tab === "contacts") void loadList(false); else if (tab === "review") setTab("review"); }} className="ml-auto rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><RefreshCw size={15} className={loading ? "animate-spin" : ""} /></button>
        <button title="Закрыть" aria-label="Закрыть" onClick={onClose} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><X size={16} /></button>
      </header>
      <nav role="tablist" aria-label="Разделы CRM" className="flex shrink-0 overflow-x-auto border-b border-[var(--border)] px-2 text-xs">
        {([["orgs", "Организации", Building2], ["contacts", "Контакты", Contact], ["review", "Проверка", ListChecks], ["dupes", "Дубли", GitMerge], ["rules", "Правила", Settings2]] as const).map(([id, label, Icon]) => <button key={id} type="button" role="tab" aria-selected={tab === id} onClick={() => { setTab(id); setQuery(""); setSelectedOrgId(null); setSelectedContactId(null); }} className={`flex items-center gap-1.5 border-b-2 px-3 py-2 ${tab === id ? "border-[var(--accent)] text-[var(--text)]" : "border-transparent text-[var(--muted)] hover:text-[var(--text)]"}`}><Icon size={13} />{label}</button>)}
      </nav>
      {(tab === "orgs" || tab === "contacts") && <div className="flex flex-wrap items-center gap-2 border-b border-[var(--border)] p-2">
        <input aria-label="Поиск" placeholder="Название, ИНН, email, телефон, город…" value={query} onChange={e => setQuery(e.target.value)} className={`${fld} min-w-44 flex-1`} />
        <select aria-label="Сортировка" className={fld} value={sort} onChange={e => setSort(e.target.value)}>{[["name", "По названию"], ["updated", "По изменению"], ["interaction", "По активности"], ["messages", "По письмам"]].map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>
        <label className="flex items-center gap-1 text-[11px]"><input type="checkbox" checked={archived} onChange={e => setArchived(e.target.checked)} />Архив</label>
        {tab === "orgs" ? <><input aria-label="ИНН" inputMode="numeric" placeholder="ИНН" value={newInn} onChange={e => setNewInn(e.target.value.replace(/\D/g, "").slice(0, 12))} className={`${fld} w-28`} /><input aria-label="Название организации" placeholder="Название" value={newOrgName} onChange={e => setNewOrgName(e.target.value)} className={`${fld} w-36`} /><button title="Создать организацию" aria-label="Создать организацию" className={btn} onClick={() => void createOrg()} disabled={![10, 12].includes(newInn.length)}><Plus size={13} /></button></> : <><input aria-label="Email контакта" placeholder="Email" value={newEmail} onChange={e => setNewEmail(e.target.value)} className={`${fld} w-44`} /><input aria-label="Имя контакта" placeholder="Имя" value={newContactName} onChange={e => setNewContactName(e.target.value)} className={`${fld} w-32`} /><button title="Создать контакт" aria-label="Создать контакт" className={btn} onClick={() => void createContact()} disabled={!newEmail.includes("@")}><Plus size={13} /></button></>}
      </div>}
      {error && <ErrorLine error={error} />}
      <div className="flex min-h-0 flex-1 flex-col">
        {tab === "orgs" && (selectedOrgId ? <OrgDetailPanel id={selectedOrgId} managers={managers} accounts={accounts} convert={convertFn} onBack={() => { setSelectedOrgId(null); void loadList(false); }} onOpenContact={id => { setTab("contacts"); setSelectedContactId(id); }} onSelectEmail={onSelectMail} onChanged={() => void loadList(false)} onError={setError} /> : <div className="min-h-0 flex-1 overflow-y-auto text-xs">
          <div className="flex items-center justify-between px-3 py-1.5 text-[10px] text-[var(--muted)]"><span>Всего: {orgTotal}</span>{loading && <span>Загрузка…</span>}</div>
          <table className="w-full text-left"><thead className="sticky top-0 bg-[var(--surface)] text-[10px] uppercase text-[var(--muted)]"><tr><th className="px-3 py-1.5">Организация</th><th>ИНН</th><th>Регион</th><th>Менеджер</th><th>Контакты</th><th>Письма</th></tr></thead><tbody>{orgs.map(o => <tr key={o.id} onClick={() => setSelectedOrgId(o.id)} className="cursor-pointer border-t border-[var(--border)] hover:bg-[var(--hover)]"><td className="px-3 py-2 font-medium">{o.name || o.shortName || "Без названия"}{o.archivedAt ? " · архив" : ""}</td><td className="font-mono">{o.inn}</td><td>{[o.city, o.region].filter(Boolean).join(", ") || "—"}</td><td>{o.managerName || "—"}</td><td>{o.contactsCount ?? 0}</td><td>{o.messagesCount ?? 0}</td></tr>)}{!orgs.length && !loading && <tr><td colSpan={6} className="p-6 text-center text-[var(--muted)]">Организаций пока нет</td></tr>}</tbody></table>
          {orgNext != null && <button type="button" className="w-full border-t border-[var(--border)] p-2 text-xs text-[var(--accent)] hover:bg-[var(--hover)]" disabled={loading} onClick={() => void loadList(true)}>Загрузить ещё</button>}
        </div>)}
        {tab === "contacts" && (selectedContactId ? <ContactDetailPanel id={selectedContactId} accounts={accounts} convert={convertFn} onBack={() => { setSelectedContactId(null); void loadList(false); }} onOpenOrg={id => { setTab("orgs"); setSelectedOrgId(id); }} onSelectEmail={onSelectMail} onChanged={() => void loadList(false)} onError={setError} /> : <div className="min-h-0 flex-1 overflow-y-auto text-xs">
          <div className="flex items-center justify-between px-3 py-1.5 text-[10px] text-[var(--muted)]"><span>Всего: {contactTotal}</span>{loading && <span>Загрузка…</span>}</div>
          <table className="w-full text-left"><thead className="sticky top-0 bg-[var(--surface)] text-[10px] uppercase text-[var(--muted)]"><tr><th className="px-3 py-1.5">Контакт</th><th>Email</th><th>Должность</th><th>Организация</th><th>Телефон</th></tr></thead><tbody>{contacts.map(c => <tr key={c.id} onClick={() => setSelectedContactId(c.id)} className="cursor-pointer border-t border-[var(--border)] hover:bg-[var(--hover)]"><td className="px-3 py-2 font-medium">{c.name || [c.lastName, c.firstName].filter(Boolean).join(" ") || "—"}{c.archivedAt ? " · архив" : ""}</td><td>{c.email}</td><td>{c.position || "—"}</td><td>{c.organizationName || "—"}</td><td>{c.phone || "—"}</td></tr>)}{!contacts.length && !loading && <tr><td colSpan={5} className="p-6 text-center text-[var(--muted)]">Контактов пока нет</td></tr>}</tbody></table>
          {contactNext != null && <button type="button" className="w-full border-t border-[var(--border)] p-2 text-xs text-[var(--accent)] hover:bg-[var(--hover)]" disabled={loading} onClick={() => void loadList(true)}>Загрузить ещё</button>}
        </div>)}
        {tab === "review" && <ReviewTab onError={setError} />}
        {tab === "dupes" && <DupesTab onError={setError} />}
        {tab === "rules" && <RulesTab onError={setError} />}
      </div>
    </section>
  </div>;
}
