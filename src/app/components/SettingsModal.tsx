"use client";
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import StorageBackupPanel from "./StorageBackupPanel";
import HelpHint from "./HelpHint";
import {
  Mail,
  Settings,
  X,
  Plus,
  Pencil,
  Trash2,
  FolderCog,
  Database,
  Palette,
  LayoutDashboard,
  UserRound,
  PenLine,
  FileText,
  SlidersHorizontal,
  Tag,
  RefreshCw,
  Plug,
  Activity,
  Sparkles,
  Check,
} from "lucide-react";
import SmtpSettings from "./SmtpSettings";
import PerformanceDiagnostics from "./PerformanceDiagnostics";
import SignatureSettings from "./SignatureSettings";
import { TemplatesPanel } from "./TemplatesModal";
import { RulesPanel } from "./RulesModal";
import { folderDisplayName } from "./folderNames";
import type { ImapConfig } from "./ConnectModal";
import type { Label } from "./workspaceTypes";
import { LABEL_PALETTE, isUrgentLabel } from "./workspaceTypes";
import type { MailStatus } from "./Sidebar";
import { useDialogs } from "./Dialogs";

type StorageCategory={id:string;label:string;bytes:number};
type StorageLogical={headers_bytes:number;bodies_bytes:number;eml_bytes:number;attachments_bytes:number;segments_bytes:number;drafts_outbox_bytes:number;settings_templates_bytes:number;total_bytes:number};
type StorageUsage={database_bytes:number;wal_bytes:number;reusable_bytes:number;raw_bytes:number;attachment_bytes:number;physical_tables_bytes:number;physical_indexes_bytes:number;mail_messages_table_bytes:number;mail_identity_index_bytes:number;document_archive_bytes:number;ai_cache_bytes:number;backups_bytes:number;backup_files:number;reclaimable_messages:number;reclaimable_bytes:number;page_size:number;page_count:number;free_pages:number;dbstat_available:boolean;dbstat_message:string|null;physical_total_bytes:number;categories:StorageCategory[];logical:StorageLogical;reclaim_enabled:boolean;reclaim_reason:string};
type TableCount={table:string;rows:number};
type KeyIssue={id:string;label:string;count:number};
type StatusCount={status:string;count:number};
type ForeignKeyViolation={table:string;rowid:number|null;parent:string;fkid:number};
type StorageDiagnostics={quick_check_ok:boolean;quick_check:string[];foreign_key_violations:number;foreign_key_samples:ForeignKeyViolation[];counts:TableCount[];composite_key_issues:KeyIssue[];duplicate_originals:number;originals:{mail_messages:number;mail_messages_bytes:number;raw_messages:number;raw_messages_bytes:number;mail_locations:number;missing_originals_by_location:number};attachments:{attachments:number;attachments_bytes:number;orphan_attachments:number;remote_parts:number;remote_attachments:number;remote_parts_missing_header:number};drafts_outbox:{drafts_total:number;drafts_linked:number;drafts_unlinked:number;operations_total:number;operations_by_status:StatusCount[];unknown_operations:number;smtp_envelopes:number;orphan_smtp_envelopes:number;sent_links:number;orphan_sent_links:number};moves:{move_jobs_by_phase:StatusCount[];ready_moves:number;orphan_move_jobs:number;pending_mail_moves:number;pending_moves_missing_message:number;pending_moves_missing_local_mail:number;legacy_moves:number;missing_mail_locations:number};processing_jobs:StatusCount[]};
function formatBytes(n:number){return n>=1073741824?(n/1073741824).toFixed(2)+" ГБ":n>=1048576?(n/1048576).toFixed(2)+" МБ":(n/1024).toFixed(1)+" КБ";}
type ProcessingFolder={account:string;folder:string;mode?:"store"|"process"};
type FolderOption={account?:string;name:string;attributes:string[];delimiter?:string|null};
type SyncProgress={account:string;folder:string;total?:number;completed?:number;status:"ready"|"syncing"|"error"};

export type SettingsTab =
  | "general"
  | "appearance"
  | "workspace"
  | "accounts"
  | "signatures"
  | "templates"
  | "rules"
  | "labels"
  | "sync"
  | "processing"
  | "integrations"
  | "ai"
  | "storage"
  | "diagnostics";

type SettingsTabDef = { id: SettingsTab; label: string; Icon: typeof Mail };
const TAB_GROUPS: { label: string; items: SettingsTabDef[] }[] = [
  {
    label: "ПРИЛОЖЕНИЕ",
    items: [
      { id: "general", label: "Основные", Icon: Settings },
      { id: "appearance", label: "Оформление", Icon: Palette },
      { id: "workspace", label: "Рабочая область", Icon: LayoutDashboard },
    ],
  },
  {
    label: "ПОЧТА",
    items: [
      { id: "accounts", label: "Аккаунты", Icon: UserRound },
      { id: "signatures", label: "Подписи", Icon: PenLine },
      { id: "templates", label: "Шаблоны", Icon: FileText },
      { id: "rules", label: "Правила сортировки", Icon: SlidersHorizontal },
      { id: "labels", label: "Метки", Icon: Tag },
      { id: "sync", label: "Синхронизация", Icon: RefreshCw },
    ],
  },
  {
    label: "ДАННЫЕ И AI",
    items: [
      { id: "integrations", label: "Реквизиты (DaData)", Icon: Plug },
      { id: "ai", label: "AI-помощник", Icon: Sparkles },
      { id: "processing", label: "Хранение по папкам", Icon: FolderCog },
    ],
  },
  {
    label: "ОБСЛУЖИВАНИЕ",
    items: [
      { id: "storage", label: "Место на диске", Icon: Database },
      { id: "diagnostics", label: "Диагностика", Icon: Activity },
    ],
  },
];
const TABS: SettingsTabDef[] = TAB_GROUPS.flatMap(group => group.items);

type Props={
  theme:"light"|"dark"|"system";
  onThemeSaved:(theme:"light"|"dark"|"system")=>void;
  syncProgress:SyncProgress[];
  defaultView:"mail"|"dialog";
  onDefaultViewSaved:(mode:"mail"|"dialog")=>void;
  onProcessingSaved:(folders:ProcessingFolder[])=>void;
  open:boolean;
  folders:FolderOption[];
  accounts:ImapConfig[];
  active:string[];
  workspaceWidth:number;
  workspacePinned:boolean;
  onWorkspaceSettings:(next:{width:number;pinned:boolean})=>Promise<boolean>;
  onWorkspaceReset:()=>Promise<boolean>;
  onClose:()=>void;
  onAdd:()=>void;
  onEdit:(a:ImapConfig)=>void;
  onRemove:(login:string)=>void;
  initialTab?:SettingsTab;
  labels?:Label[];
  onCreateLabel?:(name:string,color:string)=>Promise<Label|void>;
  onUpdateLabel?:(label:Label)=>Promise<void>;
  onDeleteLabel?:(label:Label)=>Promise<void>;
  onTemplatesChanged?:()=>void;
  onRulesChanged?:()=>void;
  selectedIds?:number[];
  mailStatus?:MailStatus;
  onOpenJournal?:()=>void;
};

export default function SettingsModal({
  theme,onThemeSaved,syncProgress,defaultView,onDefaultViewSaved,open,folders,accounts,active,workspaceWidth,workspacePinned,onWorkspaceSettings,onWorkspaceReset,onProcessingSaved,onClose,onAdd,onEdit,onRemove,
  initialTab="general",labels=[],onCreateLabel,onUpdateLabel,onDeleteLabel,onTemplatesChanged,onRulesChanged,selectedIds=[],mailStatus,onOpenJournal,
}:Props){
 const dialogs=useDialogs();
 const [section,setSection]=useState<SettingsTab>(initialTab);
 const [token,setToken]=useState("");
 const [keyConfigured,setKeyConfigured]=useState<boolean|null>(null);
 const [keySaving,setKeySaving]=useState(false);
 const [autoEnrich,setAutoEnrich]=useState<boolean|null>(null);
 const [autoSaving,setAutoSaving]=useState(false);
 const [aiEnabled,setAiEnabled]=useState<boolean>(false);
 const [aiSaving,setAiSaving]=useState(false);
 const [zvenoKeyConfigured,setZvenoKeyConfigured]=useState<boolean|null>(null);
 const [zvenoToken,setZvenoToken]=useState("");
 const [zvenoClearing,setZvenoClearing]=useState(false);
 const [aiProvider,setAiProvider]=useState("mock");
 const [aiConnections,setAiConnections]=useState<{id:string;name:string;baseUrl:string;modelFree:string;modelAnalytic:string}[]>([]);
 const [aiCatalog,setAiCatalog]=useState<{fetchedAt:number;models:{id:string;name:string;free:boolean;pricingKnown:boolean}[]}|null>(null);
 const [catalogError,setCatalogError]=useState("");
 const [catalogBusy,setCatalogBusy]=useState(false);
 const [addProvider,setAddProvider]=useState(false);
 const [providerName,setProviderName]=useState("");
 const [providerUrl,setProviderUrl]=useState("");
 const [providerRevision,setProviderRevision]=useState(0);
 const [providerError,setProviderError]=useState("");
 const chosenProvider=aiConnections.find(v=>v.id===aiProvider);
 const [aiDataConsent,setAiDataConsent]=useState(false);
 const [aiPaidAllowed,setAiPaidAllowed]=useState(false);
 const [aiWebConsent,setAiWebConsent]=useState(false);
 const [aiWebMax,setAiWebMax]=useState("3");
 const [aiMode,setAiMode]=useState("economy");
 const [aiModelFree,setAiModelFree]=useState("nvidia/nemotron-3-ultra-550b-a55b:free");
 const [aiModelAnalytic,setAiModelAnalytic]=useState("deepseek/deepseek-v4.1-flash-1214");
 const [aiMaxContext,setAiMaxContext]=useState("12000");
 const [aiMaxResponse,setAiMaxResponse]=useState("700");
 const [aiSummaryTokens,setAiSummaryTokens]=useState("16384");
 const [aiMonthly,setAiMonthly]=useState("300");
 const [aiMonthlyPaid,setAiMonthlyPaid]=useState("0");
 const [aiStyle,setAiStyle]=useState("");
 const [aiUsageText,setAiUsageText]=useState("");
 const [aiSaved,setAiSaved]=useState<Record<string,string>|null>(null);
 const [aiLoadError,setAiLoadError]=useState("");
 const [aiRevision,setAiRevision]=useState(0);
 const aiConfig={"ai-provider":aiProvider,"ai-mode":aiMode,"ai-model-free":aiModelFree,"ai-model-analytic":aiModelAnalytic,"ai-max-context-chars":aiMaxContext,"ai-max-response-tokens":aiMaxResponse,"ai-customer-summary-tokens":aiSummaryTokens,"ai-monthly-requests":aiMonthly,"ai-monthly-paid-requests":aiMonthlyPaid,"ai-style":aiStyle,"ai-web-search-max-results":aiWebMax,"ai-data-consent":String(aiDataConsent),"ai-paid-allowed":String(aiPaidAllowed),"ai-web-search-consent":String(aiWebConsent)};
 const aiDirty=!!aiSaved&&Object.entries(aiConfig).some(([key,value])=>aiSaved[key]!==value);
 const applyAi=useCallback((v:Record<string,string>)=>{setAiProvider(v["ai-provider"]);setAiMode(v["ai-mode"]);setAiModelFree(v["ai-model-free"]);setAiModelAnalytic(v["ai-model-analytic"]);setAiMaxContext(v["ai-max-context-chars"]);setAiMaxResponse(v["ai-max-response-tokens"]);setAiSummaryTokens(v["ai-customer-summary-tokens"]??"16384");setAiMonthly(v["ai-monthly-requests"]);setAiMonthlyPaid(v["ai-monthly-paid-requests"]);setAiStyle(v["ai-style"]);setAiWebMax(v["ai-web-search-max-results"]);setAiDataConsent(v["ai-data-consent"]==="true");setAiPaidAllowed(v["ai-paid-allowed"]==="true");setAiWebConsent(v["ai-web-search-consent"]==="true");},[]);
 const [crmNotice,setCrmNotice]=useState("");
 const navRef=useRef<HTMLElement>(null);
 const [signatureAccount,setSignatureAccount]=useState("");
 useEffect(()=>{if(open)setSection(initialTab);}, [open,initialTab]);
 useEffect(()=>{if(open)setSignatureAccount(old=>accounts.some(a=>a.login===old)?old:accounts[0]?.login??"");},[open,accounts]);
 const refreshKeyStatus=async()=>{try{const status=await invoke<{configured:boolean}>("dadata_key_status");setKeyConfigured(status.configured);}catch{setKeyConfigured(null);}};
 const refreshZvenoStatus=async()=>{if(aiProvider==="mock"){setZvenoKeyConfigured(null);return;}try{setZvenoKeyConfigured(await invoke<boolean>("ai_connection_key_status",{provider:aiProvider}));}catch{setZvenoKeyConfigured(null);}};
 useEffect(()=>{if(!open||section!=="ai")return;let active=true;setProviderError("");void invoke<typeof aiConnections>("ai_connections").then(rows=>{if(active)setAiConnections(rows);}).catch(e=>{if(active)setProviderError(String(e));});return()=>{active=false;};},[open,section,providerRevision]);
 useEffect(()=>{let active=true;setAiCatalog(null);setCatalogError("");setZvenoToken("");setZvenoKeyConfigured(null);if(open&&section==="ai"&&aiProvider!=="mock"){void invoke<typeof aiCatalog>("ai_connection_catalog",{provider:aiProvider,refresh:false}).then(v=>{if(active)setAiCatalog(v);}).catch(e=>{if(active)setCatalogError(String(e));});void invoke<boolean>("ai_connection_key_status",{provider:aiProvider}).then(v=>{if(active)setZvenoKeyConfigured(v);}).catch(()=>{});}return()=>{active=false;};},[open,section,aiProvider]);
 const refreshCatalog=async()=>{if(catalogBusy||aiProvider==="mock")return;setCatalogBusy(true);setCatalogError("");try{setAiCatalog(await invoke<typeof aiCatalog>("ai_connection_catalog",{provider:aiProvider,refresh:true}));}catch(e){setAiCatalog(null);setCatalogError(String(e));}finally{setCatalogBusy(false);}};
 const chooseProvider=(id:string)=>{if(id===aiProvider)return;const next=aiConnections.find(v=>v.id===id);setAiProvider(id);setAiModelFree(next?.modelFree??"");setAiModelAnalytic(next?.modelAnalytic??"");setAiDataConsent(false);setAiPaidAllowed(false);setAiWebConsent(false);setAiMode("economy");setZvenoToken("");setCatalogError("");};
 const createProvider=async()=>{if(!providerName.trim()||!providerUrl.trim()||aiSaving)return;setAiSaving(true);setProviderError("");try{const id=await invoke<string>("ai_add_connection",{name:providerName.trim(),baseUrl:providerUrl.trim()});setAiProvider(id);setAiModelFree("");setAiModelAnalytic("");setAiDataConsent(false);setAiPaidAllowed(false);setAiWebConsent(false);setAiMode("economy");setAddProvider(false);setProviderName("");setProviderUrl("");setProviderRevision(v=>v+1);}catch(e){setProviderError(String(e));}finally{setAiSaving(false);}};
 const refreshAiUsage=async()=>{try{const u=await invoke<{requests:number;totalTokens:number;cachedRequests:number;failedRequests:number;budget?:{total:number;paid:number};monthlyLimit?:number;monthlyPaidLimit?:number}>("ai_usage_summary");setAiUsageText(`Запросов: ${u.requests} · токенов: ${u.totalTokens} · из кеша: ${u.cachedRequests} · ошибок: ${u.failedRequests} · месяц: ${u.budget?.total??0}/${u.monthlyLimit??0}, платные: ${u.budget?.paid??0}/${u.monthlyPaidLimit??0}`);}catch{setAiUsageText("");}};
 useEffect(()=>{if(!open)return;setToken("");setZvenoToken("");setCrmNotice("");void refreshKeyStatus();},[open]);
 useEffect(()=>{if(!open)return;let active=true;setAiSaved(null);setAiLoadError("");
  void invoke<Record<string,string>>("ai_preferences").then(v=>{if(active){applyAi(v);setAiSaved(v);}}).catch(e=>{if(active)setAiLoadError(String(e));});
  return()=>{active=false;};
 },[open,aiRevision,applyAi]);
 useEffect(()=>{if(open&&section==="ai")void refreshAiUsage();},[open,section]);
 const saveAi=async():Promise<boolean>=>{
  if(!aiSaved||aiSaving)return false;
  setAiSaving(true);setCrmNotice("");
  try{const values=await invoke<Record<string,string>>("ai_save_preferences",{values:aiConfig});applyAi(values);setAiSaved(values);setProviderRevision(v=>v+1);setCrmNotice("Настройки AI сохранены");void refreshAiUsage();return true;}
  catch(e){setCrmNotice("Не удалось сохранить настройки AI: "+String(e));return false;}
  finally{setAiSaving(false);}
 };
 useEffect(()=>{if(!open)return;let active=true;void invoke<string|null>("load_setting",{key:"crm-dadata-auto-enabled"}).then(v=>{if(active)setAutoEnrich(v==="true");}).catch(()=>{if(active)setAutoEnrich(false);});void invoke<string|null>("load_setting",{key:"ai-enabled"}).then(v=>{if(active)setAiEnabled(v==="true");}).catch(()=>{if(active)setAiEnabled(false);});return()=>{active=false;};},[open]);
 const [viewError,setViewError]=useState("");
 const [viewSaving,setViewSaving]=useState(false);
 const [usage,setUsage]=useState<StorageUsage|null>(null);
 const [usageError,setUsageError]=useState("");
 const [usageLoading,setUsageLoading]=useState(false);
 const [compacting,setCompacting]=useState(false);
 const [compactNotice,setCompactNotice]=useState("");
 const [diagnostics,setDiagnostics]=useState<StorageDiagnostics|null>(null);
 const [diagnosticsError,setDiagnosticsError]=useState("");
 const [diagnosticsLoading,setDiagnosticsLoading]=useState(false);

 const [selected,setSelected]=useState<ProcessingFolder[]>([]);
 const [savedProcessing,setSavedProcessing]=useState<ProcessingFolder[]>([]);
 const [archiveFolders,setArchiveFolders]=useState<{account:string;folder:string;mode:string}[]>([]);
 const [archiveSaving,setArchiveSaving]=useState(false);
 const [archiveReady,setArchiveReady]=useState(false);
 const [archiveNotice,setArchiveNotice]=useState("");
 const [ready,setReady]=useState(false);
 const [saving,setSaving]=useState(false);
 const [error,setError]=useState("");
 const processingDirty=JSON.stringify(selected)!==JSON.stringify(savedProcessing);

 const [workspaceNotice,setWorkspaceNotice]=useState("");
 const [workspaceBusy,setWorkspaceBusy]=useState(false);

 const [newLabelName,setNewLabelName]=useState("");
 const [newLabelColor,setNewLabelColor]=useState("#5271ff");
 const [editingLabelId,setEditingLabelId]=useState<number|null>(null);
 const [editLabelName,setEditLabelName]=useState("");
 const [editLabelColor,setEditLabelColor]=useState("#5271ff");
 const [labelNotice,setLabelNotice]=useState("");
 const [templatesDirty,setTemplatesDirty]=useState(false);
 const [rulesDirty,setRulesDirty]=useState(false);
 const [childDirty,setChildDirty]=useState<Record<string,boolean>>({});
 const saveHandlers=useRef(new Map<string,()=>Promise<boolean>>());
 const registerHandler=useCallback((id:string,handler:(()=>Promise<boolean>)|null)=>{if(handler)saveHandlers.current.set(id,handler);else saveHandlers.current.delete(id);},[]);
 const setMemberDirty=useCallback((id:string,value:boolean)=>{setChildDirty(old=>{if(!!old[id]===value)return old;const next={...old};if(value)next[id]=true;else delete next[id];return next;});},[]);
 const [panelResetKey,setPanelResetKey]=useState(0);

 const refreshUsage=async()=>{setUsageLoading(true);setUsageError("");try{setUsage(await invoke<StorageUsage>("storage_usage"));}catch{setUsageError("Не удалось получить статистику хранилища");}finally{setUsageLoading(false);}};
 const refreshDiagnostics=async()=>{setDiagnosticsLoading(true);setDiagnosticsError("");try{setDiagnostics(await invoke<StorageDiagnostics>("storage_diagnostics"));}catch(e){setDiagnosticsError("Не удалось выполнить диагностику: "+String(e));}finally{setDiagnosticsLoading(false);}};
 const compact=async()=>{setCompacting(true);setUsageError("");setCompactNotice("");try{await invoke("compact_storage");setCompactNotice("Сжатие базы завершено");await refreshUsage();}catch(e){setUsageError("Не удалось завершить уплотнение: "+String(e));}finally{setCompacting(false);}};

 useEffect(()=>{if(!open)return;let activeFlag=true;setReady(false);setArchiveReady(false);setError("");setArchiveNotice("");void invoke<string|null>("load_setting",{key:"processing-folders"}).then(raw=>{if(activeFlag){const rows=raw?JSON.parse(raw):[];setSelected(rows);setSavedProcessing(rows);setReady(true);}}).catch(()=>{if(activeFlag)setError("Не удалось загрузить настройки обработки");});void invoke<string|null>("load_setting",{key:"document-archive-folders"}).then(raw=>{if(activeFlag){const rows=raw?JSON.parse(raw):[];if(!Array.isArray(rows))throw Error("Некорректный список папок");setArchiveFolders(rows);setArchiveReady(true);}}).catch(()=>{if(activeFlag)setArchiveNotice("Не удалось загрузить офлайн-архив. Изменения отключены до повторного открытия настроек.");});return()=>{activeFlag=false;};},[open]);
 const saveProcessing=async():Promise<boolean>=>{setSaving(true);setError("");try{await invoke("save_setting",{key:"processing-folders",payload:JSON.stringify(selected)});onProcessingSaved(selected);setSavedProcessing(selected);return true;}catch{setError("Не удалось сохранить настройки");return false;}finally{setSaving(false);}};
 const updateWorkspace=async(next:{width:number;pinned:boolean})=>{
  setWorkspaceBusy(true);setWorkspaceNotice("");
  const ok=await onWorkspaceSettings(next);
  setWorkspaceNotice(ok?"Применено и сохранено":"Не удалось сохранить настройки. Изменения применены до перезапуска.");
  setWorkspaceBusy(false);
 };
 const resetPanelLayout=async()=>{
  setWorkspaceBusy(true);setWorkspaceNotice("");
  const ok=await onWorkspaceReset();
  setWorkspaceNotice(ok?"Размеры панелей сброшены и сохранены.":"Не удалось сохранить размеры панелей.");
  setWorkspaceBusy(false);
 };

 const ref=useRef<HTMLDialogElement>(null);
 const [confirmRemove,setConfirmRemove]=useState<string|null>(null);
 const [compactConfirm,setCompactConfirm]=useState(false);
 const [keyClearConfirm,setKeyClearConfirm]=useState(false);
 const dirty=aiDirty||processingDirty||templatesDirty||rulesDirty||Object.values(childDirty).some(Boolean);
 const navigationPending=useRef(false);
 const discardChanges=()=>{
  setSelected(savedProcessing);
  if(aiSaved)applyAi(aiSaved);
  setTemplatesDirty(false);setRulesDirty(false);setChildDirty({});setPanelResetKey(k=>k+1);
 };
 const saveAllDirty=async():Promise<boolean>=>{
  if(aiDirty&&!await saveAi())return false;
  if(processingDirty&&!await saveProcessing())return false;
  if(templatesDirty){const handler=saveHandlers.current.get("templates");if(!handler||!await handler())return false;setTemplatesDirty(false);}
  if(rulesDirty){const handler=saveHandlers.current.get("rules");if(!handler||!await handler())return false;setRulesDirty(false);}
  for(const [id,isDirty] of Object.entries(childDirty)){
   if(!isDirty)continue;
   const handler=saveHandlers.current.get(id);
   if(!handler||!await handler())return false;
  }
  setChildDirty({});
  return true;
 };
 const guardUnsaved=async(title:string,message:string):Promise<boolean>=>{
  if(!dirty)return true;
  const choice=await dialogs.confirmUnsaved({title,message,saveLabel:"Сохранить",discardLabel:"Не сохранять",cancelLabel:"Отмена"});
  if(choice==="cancel")return false;
  if(choice==="discard"){discardChanges();return true;}
  return await saveAllDirty();
 };
 const requestClose=async()=>{
  if(navigationPending.current||catalogBusy||aiSaving||saving||archiveSaving||keySaving||zvenoClearing||autoSaving)return;
  navigationPending.current=true;
  try{if(await guardUnsaved("Закрыть настройки?","Есть несохранённые изменения. Сохранить их перед закрытием?"))onClose();}finally{navigationPending.current=false;}
 };
 const selectSection=async(next:SettingsTab)=>{
  if(next===section||navigationPending.current||catalogBusy||aiSaving||saving||archiveSaving||keySaving||zvenoClearing||autoSaving)return;
  navigationPending.current=true;
  try{if(await guardUnsaved("Перейти в другой раздел?","Есть несохранённые изменения. Сохранить их перед переходом?")){setSection(next);setCrmNotice("");}}finally{navigationPending.current=false;}
 };
 const onTabKeyDown=(event:React.KeyboardEvent<HTMLButtonElement>)=>{
  const index=TABS.findIndex(t=>t.id===section);
  let next=index;
  if(event.key==="ArrowDown")next=(index+1)%TABS.length;
  else if(event.key==="ArrowUp")next=(index-1+TABS.length)%TABS.length;
  else if(event.key==="Home")next=0;
  else if(event.key==="End")next=TABS.length-1;
  else return;
  event.preventDefault();
  const target=TABS[next].id;
  void selectSection(target);
  window.requestAnimationFrame(()=>navRef.current?.querySelector<HTMLButtonElement>(`[data-tab="${target}"]`)?.focus());
 };

 useEffect(()=>{if(open&&section==="storage")void refreshUsage();},[open,section]);
 useEffect(()=>{const d=ref.current;if(open&&!d?.open)d?.showModal();else if(!open&&d?.open)d.close();},[open]);
 const action="ui-tab gap-2";
 const input="ui-field w-full";
 const primary="ui-primary";

 return <dialog ref={ref} aria-label="Настройки Barabachka" onCancel={e=>{e.preventDefault();void requestClose();}} className="m-auto h-[min(780px,calc(100dvh-32px))] w-[min(1040px,calc(100vw-32px))] overflow-hidden rounded-[var(--radius-dialog)] border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--text)] shadow-[var(--elevation-lg)] backdrop:bg-black/65">
  <div className="flex h-full min-h-0 flex-col">
   <header className="flex shrink-0 items-center gap-3 border-b border-[var(--border)] bg-[var(--surface)] px-5 py-3">
    <Settings size={18} className="text-[var(--muted)]"/>
    <h2 className="flex-1 text-sm font-semibold">Настройки Barabachka</h2>
    {dirty&&<span className="rounded-full bg-[var(--warning-bg)] px-2 py-0.5 text-[11px] text-[var(--warning)]">Есть несохранённые изменения</span>}
    <button type="button" aria-label="Закрыть настройки" title="Закрыть (Escape)" onClick={()=>void requestClose()} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><X size={18}/></button>
   </header>
   <div className="grid min-h-0 flex-1 grid-cols-[clamp(148px,38%,210px)_minmax(0,1fr)]">
    <nav ref={navRef} role="tablist" aria-label="Разделы настроек" aria-orientation="vertical" className="min-h-0 min-w-0 overflow-y-auto border-r border-[var(--border)] bg-[var(--sidebar)] p-2">
     {TAB_GROUPS.map(group=><div key={group.label} className="mb-2 last:mb-0">
      <div className="px-2 pb-1 pt-1.5 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]">{group.label}</div>
      {group.items.map(({id,label,Icon})=><button key={id} type="button" role="tab" data-tab={id} id={`settings-tab-${id}`} aria-selected={section===id} aria-controls={`settings-panel-${id}`} tabIndex={section===id?0:-1} onClick={()=>void selectSection(id)} onKeyDown={onTabKeyDown} className={`mb-0.5 flex w-full items-start gap-2 rounded-[var(--radius-sm)] px-2.5 py-2 text-left text-[13px] leading-snug ${section===id?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--text-secondary)] hover:bg-[var(--hover)]"}`}><Icon size={15} className="mt-0.5 shrink-0 opacity-80"/><span className="min-w-0 flex-1 whitespace-normal break-words">{label}</span></button>)}
     </div>)}
    </nav>
    <section role="tabpanel" id={`settings-panel-${section}`} aria-labelledby={`settings-tab-${section}`} className="min-h-0 min-w-0 overflow-y-auto p-5">

     {section==="general"&&<div>
      <h3 className="text-base font-semibold">Основные</h3>
      <label className="mt-5 block max-w-sm text-sm">Режим просмотра по умолчанию
       <select disabled={viewSaving} value={defaultView} className={input+" mt-2"} onChange={async e=>{const mode=e.target.value as "mail"|"dialog";setViewSaving(true);setViewError("");try{await invoke("save_setting",{key:"default-mail-view",payload:mode});onDefaultViewSaved(mode);}catch{setViewError("Не удалось сохранить настройку");}finally{setViewSaving(false);}}}>
        <option value="mail">Письмо</option><option value="dialog">Переписка</option>
       </select>
      </label>
      <p className="mt-2 text-xs text-[var(--muted)]">Применяется при запуске приложения.</p>
      {viewError&&<p role="alert" className="mt-2 text-xs text-[var(--error)]">{viewError}</p>}
      <p className="mt-5 text-xs text-[var(--muted)]">Горячие клавиши: J/K — навигация по письмам, R — ответ, A — ответить всем, F — переслать, S — важное, C — написать, / — поиск, Cmd/Ctrl+K — поиск папки. Опасные клавиши удаления и архивации отключены.</p>
     </div>}

     {section==="appearance"&&<div>
      <h3 className="text-base font-semibold">Оформление</h3>
      <label className="mt-5 block max-w-sm text-sm">Цветовая тема
       <select disabled={viewSaving} value={theme} className={input+" mt-2"} onChange={async e=>{const value=e.target.value as "light"|"dark"|"system";setViewSaving(true);setViewError("");try{await invoke("save_setting",{key:"interface-theme",payload:value});onThemeSaved(value);}catch{setViewError("Не удалось сохранить тему");}finally{setViewSaving(false);}}}>
        <option value="light">Светлая</option><option value="dark">Тёмная</option><option value="system">Системная</option>
       </select>
      </label>
      <p className="mt-2 text-xs text-[var(--muted)]">Тема применяется сразу. Анимации отключаются системной настройкой «Уменьшить движение».</p>
      {viewError&&<p role="alert" className="mt-2 text-xs text-[var(--error)]">{viewError}</p>}
     </div>}

     {section==="workspace"&&<div className="max-w-md">
      <h3 className="text-base font-semibold">Рабочее пространство</h3>
      <p className="mt-1 text-xs text-[var(--muted)]">Размеры панелей сохраняются автоматически. Карточка клиента может быть закреплена или временно открыта поверх рабочей области.</p>
      <label className="mt-4 flex items-center gap-2 text-sm"><input type="checkbox" checked={workspacePinned} onChange={e=>void updateWorkspace({width:workspaceWidth,pinned:e.target.checked})}/>Закреплять карточку клиента при открытии</label>
      <label className="mt-4 block text-sm">Ширина карточки клиента: {workspaceWidth} px
       <input type="range" min={220} max={440} step={10} value={workspaceWidth} onChange={e=>void updateWorkspace({width:Number(e.target.value),pinned:workspacePinned})} className="mt-2 w-full accent-[var(--accent)]"/>
      </label>
      <div className="mt-4 flex flex-wrap gap-2">
       <button type="button" disabled={workspaceBusy} onClick={()=>void resetPanelLayout()} className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50">Сбросить размеры панелей</button>
       {workspaceBusy&&<span className="self-center text-xs text-[var(--muted)]">Сохранение…</span>}
      </div>
      <p className="mt-2 text-xs text-[var(--muted)]">Изменения ширины и закрепления применяются сразу и сохраняются в SQLite.</p>
      {workspaceNotice&&<p role="status" className="mt-2 text-xs text-[var(--muted)]">{workspaceNotice}</p>}
     </div>}

     {section==="accounts"&&<div>
      <h3 className="text-base font-semibold">Почтовые аккаунты</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Управление входящей (IMAP) и исходящей (SMTP) почтой. Письма на сервере не изменяются.</p>
      {accounts.map(a=><article key={a.login} className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
       <div className="flex items-center gap-2"><Mail size={16} className="text-[var(--accent)]"/><span className="min-w-0 flex-1 truncate text-sm font-medium">{a.login}</span></div>
       <p className="mt-2 text-xs text-[var(--muted)]">{a.host}:{a.port} · IMAP</p>
       <p className="mt-2 text-xs text-[var(--muted)]">{active.includes(a.login)?"● Подключение проверено":"○ Не подключён"} · {a.password?"Пароль сохранён":"Пароль не сохранён"}</p>
       <div className="mt-3 flex flex-wrap gap-2 border-t border-[var(--border)] pt-2"><button className={action} onClick={()=>onEdit(a)}><Pencil size={14}/>Изменить / подключить</button><button className={action} onClick={()=>setConfirmRemove(a.login)}><Trash2 size={14}/>Удалить</button></div>
       {open&&<details className="mt-2 border-t border-[var(--border)]"><summary className="cursor-pointer py-2 text-xs font-medium">Исходящая почта (SMTP){childDirty["smtp:"+JSON.stringify([a.host,a.port,a.login])]?" · есть изменения":""}</summary><SmtpSettings key={`${panelResetKey}:${JSON.stringify([a.host,a.port,a.login])}`} account={a} folders={folders.filter(f=>f.account===a.login)} showSignatures={false} onDirtyChange={dirty=>{const id="smtp:"+JSON.stringify([a.host,a.port,a.login]);setMemberDirty(id,dirty);}} onRegisterSave={handler=>registerHandler("smtp:"+JSON.stringify([a.host,a.port,a.login]),handler)}/></details>}
       {confirmRemove===a.login&&<div className="mt-2 rounded border border-[var(--error)]/40 bg-[var(--error-bg)] p-3 text-xs">Удалить аккаунт из приложения? Письма на сервере останутся.<div className="mt-2 flex gap-3"><button className="text-[var(--error)]" onClick={()=>{onRemove(a.login);setConfirmRemove(null);}}>Удалить</button><button onClick={()=>setConfirmRemove(null)}>Отмена</button></div></div>}
      </article>)}
      <button onClick={onAdd} className="flex w-full items-center justify-center gap-2 rounded-[var(--radius-md)] bg-[var(--accent)] p-3 text-sm text-[var(--on-accent)] hover:bg-[var(--accent-hover)]"><Plus size={16}/>Добавить аккаунт</button>
     </div>}

     {section==="signatures"&&<div>
      <h3 className="text-base font-semibold">Подписи</h3>
      <p className="mb-3 mt-1 text-xs text-[var(--muted)]">HTML и обычный текст, отдельные варианты для нового письма, ответа и пересылки.</p>
      {accounts.length===0?<p className="text-sm text-[var(--muted)]">Сначала добавьте почтовый аккаунт.</p>:<>
       <label className="mb-2 block max-w-sm text-xs text-[var(--muted)]">Аккаунт
        <select value={signatureAccount} onChange={async e=>{const next=e.target.value;if(next===signatureAccount)return;if(!await guardUnsaved("Сменить аккаунт подписей?","Есть несохранённые изменения подписи. Сохранить их перед сменой аккаунта?"))return;setSignatureAccount(next);}} className={input+" mt-1"}>{accounts.map(a=><option key={a.login} value={a.login}>{a.login}</option>)}</select>
       </label>
       {accounts.filter(a=>a.login===signatureAccount).map(a=>{const key="smtp:"+JSON.stringify([a.host,a.port,a.login]);return <SignatureSettings key={`${panelResetKey}:${key}`} accountKey={key} login={a.login} onDirtyChange={dirty=>setMemberDirty("signature:"+key,dirty)} onRegisterSave={handler=>registerHandler("signature:"+key,handler)}/>;})}
      </>}
     </div>}

     {section==="templates"&&<TemplatesPanel key={`templates-${panelResetKey}`} onChanged={onTemplatesChanged} onDirtyChange={setTemplatesDirty} onRegisterSave={handler=>registerHandler("templates",handler)}/>}
     {section==="rules"&&<RulesPanel key={`rules-${panelResetKey}`} labels={labels} folders={Array.from(new Set(folders.filter(f=>!f.attributes.some(a=>/noselect|trash|archive/i.test(a))&&!/(^|[/.])(trash|deleted|deleted items|archive|archives|корзина|удаленные|удалённые|архив)$/i.test(folderDisplayName(f.name,f.attributes,f.delimiter))).map(f=>f.name)))} selectedIds={selectedIds} onChanged={onRulesChanged} onDirtyChange={setRulesDirty} onRegisterSave={handler=>registerHandler("rules",handler)}/>}

     {section==="labels"&&<div className="max-w-xl">
      <h3 className="text-base font-semibold">Метки</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Метки хранятся локально и не изменяют письма на сервере. Красная системная метка «Срочно» не переименовывается и не удаляется; она не заменяет IMAP-звёздочку «Важное».</p>
      <form className="mb-4 space-y-2 rounded-[var(--radius-md)] border border-[var(--border)] p-3" onSubmit={async e=>{e.preventDefault();const name=newLabelName.trim();if(!name||!onCreateLabel)return;try{await onCreateLabel(name,newLabelColor);setNewLabelName("");setLabelNotice("Метка создана");}catch(err){setLabelNotice("Не удалось создать метку: "+String(err));}}}>
       <div className="flex flex-wrap items-center gap-2">
        <input aria-label="Название новой метки" value={newLabelName} onChange={e=>setNewLabelName(e.target.value)} placeholder="Название метки" className={input+" min-w-0 flex-1"}/>
        <button type="submit" disabled={!newLabelName.trim()} className={primary}>Создать</button>
       </div>
       <div role="group" aria-label="Палитра цвета новой метки" className="flex flex-wrap items-center gap-1.5">
        {LABEL_PALETTE.map(color=><button key={color} type="button" title={color} aria-label={"Цвет "+color} aria-pressed={newLabelColor.toLowerCase()===color.toLowerCase()} onClick={()=>setNewLabelColor(color)} className={`h-6 w-6 rounded-full border-2 ${newLabelColor.toLowerCase()===color.toLowerCase()?"border-[var(--text)]":"border-transparent"}`} style={{background:color}}/>)}
        <input type="color" aria-label="Другой цвет новой метки" value={newLabelColor} onChange={e=>setNewLabelColor(e.target.value)} className="h-7 w-7 cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"/>
       </div>
      </form>
      {labels.length===0?<p className="text-sm text-[var(--muted)]">Меток пока нет.</p>:<div className="divide-y divide-[var(--border)] rounded-[var(--radius-md)] border border-[var(--border)]">
       {labels.map(l=>{
        const system=isUrgentLabel(l);
        const editing=editingLabelId===l.id;
        return <div key={l.id} className="p-2 text-sm">
         {editing?<div className="space-y-2">
          <div className="flex flex-wrap items-center gap-2">
           <span className="h-3 w-3 shrink-0 rounded-full" style={{background:editLabelColor}}/>
           <input aria-label={"Новое название метки "+l.name} value={editLabelName} onChange={e=>setEditLabelName(e.target.value)} className={input+" min-w-0 flex-1"}/>
          </div>
          <div role="group" aria-label={"Палитра цвета метки "+l.name} className="flex flex-wrap items-center gap-1.5">
           {LABEL_PALETTE.map(color=><button key={color} type="button" title={color} aria-label={"Цвет "+color} aria-pressed={editLabelColor.toLowerCase()===color.toLowerCase()} onClick={()=>setEditLabelColor(color)} className={`h-6 w-6 rounded-full border-2 ${editLabelColor.toLowerCase()===color.toLowerCase()?"border-[var(--text)]":"border-transparent"}`} style={{background:color}}/>)}
           <input type="color" aria-label={"Другой цвет метки "+l.name} value={editLabelColor} onChange={e=>setEditLabelColor(e.target.value)} className="h-7 w-7 cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"/>
          </div>
          <div className="flex flex-wrap gap-2">
           <button type="button" className={primary} disabled={!editLabelName.trim()} onClick={async()=>{if(!onUpdateLabel||!editLabelName.trim())return;try{await onUpdateLabel({...l,name:editLabelName.trim(),color:editLabelColor});setEditingLabelId(null);setLabelNotice("Метка обновлена");}catch(err){setLabelNotice("Не удалось изменить метку: "+String(err));}}}>Сохранить</button>
           <button type="button" className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)]" onClick={()=>setEditingLabelId(null)}>Отмена</button>
          </div>
         </div>:<div className="flex items-center gap-2">
          <span className="h-3 w-3 shrink-0 rounded-full" style={{background:l.color}}/>
          <span className="min-w-0 flex-1 break-words">{l.name}</span>
          {system&&<span className="shrink-0 rounded-full border border-[var(--border)] px-1.5 py-0.5 text-[10px] text-[var(--muted)]">системная</span>}
          {!system&&onUpdateLabel&&<button type="button" title="Изменить метку" aria-label={"Изменить метку "+l.name} onClick={()=>{setEditingLabelId(l.id);setEditLabelName(l.name);setEditLabelColor(l.color);}} className={action}><Pencil size={14}/>Изменить</button>}
          {!system&&onDeleteLabel&&<button type="button" title="Удалить метку" aria-label={"Удалить метку "+l.name} onClick={async()=>{if(!await dialogs.confirm({title:"Удалить метку?",message:"Метка «"+l.name+"» будет удалена. Письма не удаляются — удаляется только назначение этой метки.",confirmLabel:"Удалить",danger:true}))return;try{await onDeleteLabel(l);setLabelNotice("Метка удалена");}catch(err){setLabelNotice("Не удалось удалить метку: "+String(err));}}} className={action+" text-[var(--error)]"}><Trash2 size={14}/>Удалить</button>}
         </div>}
        </div>;
       })}
      </div>}
      {labelNotice&&<p role="status" className="mt-2 text-xs text-[var(--muted)]">{labelNotice}</p>}
     </div>}

     {section==="sync"&&<div>
      <h3 className="text-base font-semibold">Синхронизация</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Фоновая индексация всей истории. Письма на сервере не удаляются.</p>
      {accounts.map(a=><article key={a.login} className="mb-4 rounded-[var(--radius-md)] border border-[var(--border)] p-3"><h4 className="mb-2 text-sm font-medium">{a.login}</h4>
       {Array.from(new Set(["INBOX",...folders.filter(f=>f.account===a.login&&!f.attributes.some(x=>x.toLowerCase().includes("noselect"))).map(f=>f.name)])).map(name=>{const p=syncProgress.find(x=>x.account===a.login&&x.folder===name);return <div key={name} className="border-t border-[var(--border)] py-2 text-xs"><div className="flex justify-between gap-2"><span>{folderDisplayName(name)}</span><span>{p?.status==="error"?"Ошибка, повтор":p?.total!==undefined?`${p.completed??0} / ${p.total}`:"Ожидание"}</span></div>{p?.total!==undefined&&<progress className="mt-1 h-1 w-full" max={Math.max(1,p.total)} value={p.total===0?1:p.completed??0}/>}</div>})}
      </article>)}
      {accounts.length===0&&<p className="text-sm text-[var(--muted)]">Аккаунты не подключены.</p>}
     </div>}

     {section==="processing"&&<div>
      <h3 className="text-base font-semibold">Обработка данных</h3>
      <p className="mb-3 mt-1 text-xs text-[var(--muted)]">Выберите режим хранения для каждой папки. Папка вне списка работает в режиме «Только индекс».</p>
      <div className="mb-5 space-y-2 rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--list)] p-3 text-xs text-[var(--muted)]">
       <p><strong className="text-[var(--text)]">Только индекс</strong> — локально хранятся заголовки и индекс; оригинал письма и вложения загружаются с сервера при открытии или скачивании.</p>
       <p><strong className="text-[var(--text)]">Хранение файлов</strong> — оригинал письма (EML) и вложения сохраняются локально; автоматическая обработка MIME, документов и CRM не запускается.</p>
       <p><strong className="text-[var(--text)]">Хранение и обработка</strong> — оригинал сохраняется локально, дополнительно выполняются фоновая обработка MIME, извлечение документов и анализ для CRM.</p>
       <p>Хранение оригиналов занимает место на диске. Смена режима применяется после сохранения и не удаляет уже сохранённые файлы автоматически.</p>
      </div>
      {accounts.map(a=>{const account=JSON.stringify([a.host,a.port,a.login]);const names=Array.from(new Set(["INBOX",...folders.filter(f=>f.account===a.login&&!f.attributes.some(x=>x.toLowerCase().includes("noselect"))).map(f=>f.name)]));return <article key={account} className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4"><h4 className="mb-3 text-sm font-medium">{a.login}</h4>{names.map(folder=><div key={folder} className="flex flex-wrap items-center gap-2 py-1 text-sm text-[var(--text)]"><span className="min-w-0 flex-1 break-all">{folderDisplayName(folder)}</span><select aria-label={`Режим обработки ${folder}`} className="max-w-[210px] rounded-md border border-[var(--border)] bg-[var(--input)] p-2 text-xs" disabled={!ready||saving} value={selected.find(f=>f.account===account&&f.folder===folder)?.mode??(selected.some(f=>f.account===account&&f.folder===folder)?"process":"index")} onChange={e=>{const mode=e.target.value;setSelected(old=>{const rest=old.filter(f=>f.account!==account||f.folder!==folder);return mode==="store"||mode==="process"?[...rest,{account,folder,mode}]:rest;});}}><option value="index">Только индекс</option><option value="store">Хранение файлов</option><option value="process">Хранение и обработка</option></select><label className="flex items-center gap-1 text-[11px] text-[var(--muted)]"><input type="checkbox" disabled={!archiveReady||archiveSaving} checked={archiveFolders.some(f=>f.account===account&&f.folder===folder&&f.mode==="commercial")} onChange={async e=>{const enabled=e.target.checked;setArchiveSaving(true);setArchiveNotice("");try{const next=[...archiveFolders.filter(f=>f.account!==account||f.folder!==folder),...(enabled?[{account,folder,mode:"commercial"}]:[])];await invoke("save_setting",{key:"document-archive-folders",payload:JSON.stringify(next)});setArchiveFolders(next);setArchiveNotice(enabled?"Офлайн-архив включён для папки":"Офлайн-архив выключен для папки");}catch(err){setError("Не удалось сохранить офлайн-архив: "+String(err));}finally{setArchiveSaving(false);}}}/>офлайн-архив</label></div>)}</article>})}
      <p className="mb-3 text-xs text-[var(--muted)]">Офлайн-архив коммерческих документов (PDF, Office, сканы) включается отдельно для папки. По умолчанию выключен; при включении фоново скачиваются только документы выбранной папки, с дедупликацией и возобновлением. Массовое скачивание всех вложений не выполняется.</p>
      {archiveNotice&&<p role="status" className="mb-2 text-xs text-[var(--muted)]">{archiveNotice}</p>}
      {error&&<p role="alert" className="mb-3 text-xs text-[var(--error)]">{error}</p>}
      <button type="button" disabled={!ready||saving||!processingDirty} onClick={()=>void saveProcessing()} className={primary}>{saving?"Сохранение…":"Сохранить"}</button>
     </div>}

     {section==="integrations"&&<div className="max-w-md">
      <h3 className="text-base font-semibold">Реквизиты организаций · DaData</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">DaData используется для определения организаций по ИНН. Ключ хранится в системном хранилище секретов (macOS Keychain / Windows Credential Manager) и не записывается в SQLite.</p>
      <p className="mb-2 text-xs" role="status">{keyConfigured===null?"Состояние ключа недоступно":keyConfigured?"Ключ DaData сохранён в Keychain":"Ключ DaData не задан"}</p>
      <label className="block text-sm">{keyConfigured?"Заменить API-ключ DaData":"API-ключ DaData"}
       <input type="password" autoComplete="off" placeholder={keyConfigured?"Введите новый ключ":"Введите ключ"} className={input+" mt-2"} value={token} onChange={e=>setToken(e.target.value)} disabled={keySaving}/>
      </label>
      <div className="mt-3 flex flex-wrap items-center gap-2">
       <button type="button" disabled={keySaving||!token.trim()} className={primary} onClick={async()=>{setKeySaving(true);setCrmNotice("");try{await invoke("save_dadata_key",{token:token.trim()});setToken("");await refreshKeyStatus();setCrmNotice("Ключ сохранён в системном хранилище");}catch(e){setCrmNotice("Не удалось сохранить ключ: "+String(e));}finally{setKeySaving(false);}}}>{keySaving?"Сохранение…":keyConfigured?"Заменить ключ":"Сохранить ключ"}</button>
       {keyConfigured&&<button type="button" disabled={keySaving} onClick={()=>setKeyClearConfirm(true)} className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50">Удалить ключ</button>}
      </div>
      {keyClearConfirm&&<div className="mt-3 rounded-[var(--radius-md)] border border-[var(--border)] p-3 text-xs">Удалить ключ DaData из системного хранилища? Определение организаций по ИНН перестанет работать до ввода нового ключа.<div className="mt-2 flex gap-3"><button type="button" disabled={keySaving} onClick={async()=>{setKeySaving(true);setCrmNotice("");try{await invoke("clear_dadata_key");setKeyClearConfirm(false);await refreshKeyStatus();setCrmNotice("Ключ удалён из системного хранилища");}catch(e){setCrmNotice("Не удалось удалить ключ: "+String(e));}finally{setKeySaving(false);}}} className="text-[var(--error)]">Удалить</button><button type="button" onClick={()=>setKeyClearConfirm(false)}>Отмена</button></div></div>}
      {typeof keyConfigured==="boolean"&&<label className="mt-4 flex items-start gap-2 text-sm">
       <input type="checkbox" className="mt-0.5" checked={autoEnrich===true} disabled={autoSaving||!keyConfigured} onChange={async e=>{const next=e.target.checked;setAutoSaving(true);setCrmNotice("");try{await invoke("save_setting",{key:"crm-dadata-auto-enabled",payload:String(next)});setAutoEnrich(next);setCrmNotice(next?"Автоматическое обогащение включено":"Автоматическое обогащение выключено");}catch(error){setCrmNotice("Не удалось сохранить настройку: "+String(error));}finally{setAutoSaving(false);}}}/>
       <span>Автоматически уточнять реквизиты организаций по ИНН<small className="mt-1 block text-xs text-[var(--muted)]">Передаются только ИНН и КПП. Ручные поля, фактические адреса и связи сохраняются; письма и документы не отправляются. Работает в фоне с ограничением частоты запросов.</small></span>
      </label>}
      {crmNotice&&<p role="status" className="mt-2 text-xs text-[var(--muted)]">{crmNotice}</p>}
     </div>}

     {section==="ai"&&<div className="max-w-xl"><div className="flex items-center gap-2"><h3 className="text-base font-semibold">AI-помощник</h3><HelpHint label="AI-помощник">Подключения, модели, разрешения и лимиты. Выбранный провайдер используется для обычных AI-функций.</HelpHint></div>
      <div className="mt-4 space-y-3 text-xs">
       <label className="flex items-start gap-2 text-sm">
        <input type="checkbox" className="mt-0.5" checked={aiEnabled} disabled={aiSaving||(!aiEnabled&&(!aiSaved||aiDirty))} onChange={async e=>{const next=e.target.checked;setAiSaving(true);setCrmNotice("");try{await invoke("save_setting",{key:"ai-enabled",payload:String(next)});setAiEnabled(next);setCrmNotice(next?"AI-функции включены":"AI-функции отключены");}catch(error){setCrmNotice("Не удалось сохранить настройку: "+String(error));}finally{setAiSaving(false);}}}/>
        <span>Включить AI-функции<small className="mt-1 block text-[var(--muted)]">Явное включение. Черновики никогда не отправляются автоматически.</small></span>
       </label>
       {!aiSaved&&<p role="status" className="text-[var(--muted)]">{aiLoadError?"Не удалось загрузить настройки AI: "+aiLoadError:"Загрузка настроек AI…"}{aiLoadError&&<button type="button" className="ml-2 underline" onClick={()=>setAiRevision(v=>v+1)}>Повторить</button>}</p>}
       <fieldset disabled={!aiSaved||aiSaving||zvenoClearing||catalogBusy} className="min-w-0 space-y-3 border-0 p-0 disabled:opacity-60"><h4 className="font-medium">Подключение и разрешения</h4>
       <div className="flex items-end gap-2"><label className="min-w-0 flex-1">Активный провайдер
        <select className="ui-field mt-1 w-full" value={aiProvider} onChange={e=>chooseProvider(e.target.value)}>
         <option value="mock">Локальная демонстрация (без сети)</option>
         {!aiConnections.some(v=>v.id==="zveno")&&<option value="zveno">Zveno.ai</option>}
         {aiConnections.map(v=><option key={v.id} value={v.id}>{v.name}</option>)}
         {aiProvider!=="mock"&&aiProvider!=="zveno"&&!chosenProvider&&<option value={aiProvider}>Подключение загружается…</option>}
        </select></label><button type="button" className="ui-button" onClick={()=>setAddProvider(v=>!v)}>{addProvider?"Отмена":"+ Провайдер"}</button></div>
       {addProvider&&<div className="space-y-2 rounded-lg border border-[var(--border)] p-3"><label className="block">Название<input className="ui-field mt-1 w-full" value={providerName} maxLength={80} onChange={e=>setProviderName(e.target.value)} placeholder="Например, OpenRouter"/></label><label className="block">Базовый URL API<input className="ui-field mt-1 w-full" value={providerUrl} onChange={e=>setProviderUrl(e.target.value)} placeholder="https://openrouter.ai/api/v1"/></label><p className="text-[var(--muted)]">OpenAI-совместимый HTTPS API с /models и /chat/completions. Не вводите ключ в URL.</p><button type="button" className="ui-primary" disabled={!providerName.trim()||!providerUrl.trim()} onClick={()=>void createProvider()}>Добавить подключение</button></div>}
       {providerError&&<p role="alert" className="text-[var(--error)]">{providerError}</p>}
       {aiProvider!=="mock"&&<div className="space-y-2 rounded-lg border border-[var(--border)] p-3">
        <p className="break-all text-[var(--muted)]">{chosenProvider?.baseUrl||(aiProvider==="zveno"?"https://api.zveno.ai/v1":"")}</p>
        <p className="font-medium">API-ключ</p><p className="text-[var(--muted)]" role="status">{zvenoKeyConfigured===null?"Состояние ключа недоступно":zvenoKeyConfigured?"Ключ сохранён в системном хранилище":"Ключ не задан"}</p>
        <input type="password" autoComplete="off" placeholder="Введите API-ключ" className="ui-field w-full" value={zvenoToken} onChange={e=>setZvenoToken(e.target.value)}/>
        <div className="flex flex-wrap gap-2">
         <button type="button" disabled={!zvenoToken.trim()} className="ui-button" onClick={async()=>{setAiSaving(true);setCrmNotice("");try{await invoke("ai_connection_save_key",{provider:aiProvider,token:zvenoToken.trim()});setZvenoToken("");setAiCatalog(null);await refreshZvenoStatus();setCrmNotice("Ключ сохранён в системном хранилище");}catch(e){setCrmNotice("Не удалось сохранить ключ: "+String(e));}finally{setAiSaving(false);}}}>{zvenoKeyConfigured?"Заменить ключ":"Сохранить ключ"}</button>
         {zvenoKeyConfigured&&<button type="button" className="ui-button text-[var(--error)]" onClick={async()=>{if(!await dialogs.confirm({title:"Удалить ключ провайдера?",message:"Подключение станет недоступно до ввода нового ключа.",confirmLabel:"Удалить",danger:true}))return;setZvenoClearing(true);try{await invoke("ai_connection_clear_key",{provider:aiProvider});setAiCatalog(null);await refreshZvenoStatus();}catch(e){setCrmNotice(String(e));}finally{setZvenoClearing(false);}}}>Удалить ключ</button>}
         <button type="button" disabled={!zvenoKeyConfigured||catalogBusy} className="ui-primary" onClick={()=>void refreshCatalog()}>{catalogBusy?"Загрузка…":"Загрузить модели"}</button>
        </div>
        {catalogError&&<p role="alert" className="text-[var(--error)]">{catalogError}</p>}
        {aiCatalog&&<p className="text-[var(--muted)]">{aiCatalog.models.length} моделей · {aiCatalog.models.filter(m=>m.free).length} с нулевой ценой · {aiCatalog.fetchedAt>0?new Date(aiCatalog.fetchedAt*1000).toLocaleString("ru-RU"):"каталог не актуален"}{Date.now()/1000-aiCatalog.fetchedAt>=86400?" · обновите каталог":""}</p>}
        <p className="text-[11px] text-[var(--muted)]">Загрузка каталога не передаёт письма. Данные для AI отправляются только после отдельного разрешения.</p>
       </div>}
       <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-0.5" checked={aiDataConsent} onChange={e=>setAiDataConsent(e.target.checked)}/>
        <span>Разрешить передачу данных выбранному внешнему AI-сервису (только контекст одного письма/источников, без полного архива)</span>
       </label>
       <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-0.5" checked={aiPaidAllowed} disabled={!aiDataConsent||aiProvider==="mock"} onChange={e=>setAiPaidAllowed(e.target.checked)}/>
        <span>Разрешить платную/аналитическую модель (без отдельного разрешения используется только бесплатная)</span>
       </label>
       <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-0.5" checked={aiWebConsent} disabled={!aiDataConsent||aiProvider!=="zveno"} onChange={e=>setAiWebConsent(e.target.checked)}/>
        <span>Разрешить платный веб-поиск Zveno.ai для проверки контрагентов (отдельное согласие)<small className="mt-1 block text-xs text-[var(--muted)]">Передаются только публичные ИНН/ОГРН/КПП/название/сайт; переписка, документы и заметки не отправляются. Только по кнопке, без автоматических запросов. Веб-поиск может тарифицироваться даже при использовании бесплатной модели. Стоимость зависит от тарифа провайдера. Ответственность за проверку остаётся на пользователе.</small></span>
       </label>
       <details className="border-t border-[var(--border)] pt-2"><summary className="cursor-pointer font-medium">Параметры веб-поиска</summary><label className="mt-2 block">Максимум результатов веб-поиска (1–5)<input inputMode="numeric" className="mt-1 w-24 rounded border border-[var(--border)] bg-[var(--input)] p-2" value={aiWebMax} onChange={e=>setAiWebMax(e.target.value)}/></label></details>
       <label className="block">Режим
        <select className="mt-1 w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" value={aiMode} onChange={e=>setAiMode(e.target.value)}>
         <option value="economy">Экономичный (бесплатная модель)</option>
         <option value="auto">Сбалансированный (аналитическая модель для сложных подборок)</option>
         <option value="analytic">Аналитический (нужно разрешение платной модели)</option>
        </select>
       </label>
       {aiProvider!=="mock"&&<div className="space-y-2 border-t border-[var(--border)] pt-3"><div className="flex items-center gap-2"><h4 className="font-medium">Выбор моделей</h4><HelpHint label="Выбор моделей">Бесплатный режим требует подтверждённой нулевой цены в каталоге (кроме прежнего Zveno до первой проверки). Каталог действителен 24 часа. Неизвестная цена требует разрешения платных запросов. При ошибке автоматического платного переключения нет.</HelpHint></div>
        <label className="block">Бесплатная модель<select className="ui-field mt-1 w-full" value={aiModelFree} onChange={e=>setAiModelFree(e.target.value)}><option value="">Не выбрана</option>{aiModelFree&&!aiCatalog?.models.some(m=>m.id===aiModelFree&&m.free)&&<option value={aiModelFree}>{aiModelFree} (требуется проверка каталога)</option>}{aiCatalog?.models.filter(m=>m.free).map(m=><option key={m.id} value={m.id}>{m.name} · {m.id}</option>)}</select></label>
        <label className="block">Производительная модель<select className="ui-field mt-1 w-full" value={aiModelAnalytic} onChange={e=>setAiModelAnalytic(e.target.value)}><option value="">Не выбрана</option>{aiModelAnalytic&&!aiCatalog?.models.some(m=>m.id===aiModelAnalytic)&&<option value={aiModelAnalytic}>{aiModelAnalytic} (текущая)</option>}{aiCatalog?.models.map(m=><option key={m.id} value={m.id}>{m.name} · {m.id} · {m.free?"0":m.pricingKnown?"платная":"цена неизвестна"}</option>)}</select></label>
        
       </div>}
       <details className="space-y-2 border-t border-[var(--border)] pt-2"><summary className="cursor-pointer font-medium">Технические ограничения</summary>
       <div className="grid grid-cols-2 gap-2">
        <div><div className="flex items-center gap-1"><label htmlFor="ai-context-limit">Лимит контекста</label><HelpHint label="Лимит контекста">Максимальный размер передаваемых данных в символах.</HelpHint></div><input id="ai-context-limit" inputMode="numeric" className="ui-field mt-1 w-full" value={aiMaxContext} onChange={e=>setAiMaxContext(e.target.value)}/></div>
        <div><div className="flex items-center gap-1"><label htmlFor="ai-response-limit">Обычный ответ</label><HelpHint label="Обычный ответ">Лимит выходных токенов для обычных AI-функций, не для анализа клиента.</HelpHint></div><input id="ai-response-limit" inputMode="numeric" className="ui-field mt-1 w-full" value={aiMaxResponse} onChange={e=>setAiMaxResponse(e.target.value)}/></div>
       </div>
       <div><div className="flex items-center gap-2"><label htmlFor="ai-summary-token-limit">Лимит анализа клиента</label><HelpHint label="Лимит анализа клиента">256–32768 токенов; стандартный предел 16384, включая возможные рассуждения. Для поддерживаемых DeepSeek V4 запрашивается режим без рассуждений.</HelpHint></div><input id="ai-summary-token-limit" type="number" min={256} max={32768} className="ui-field mt-1 w-full" value={aiSummaryTokens} onChange={e=>setAiSummaryTokens(e.target.value)}/><p className="mt-1 text-[11px] text-[var(--muted)]">Больший лимит может увеличить стоимость запроса.</p></div>
       </details><div className="flex items-center gap-2 border-t border-[var(--border)] pt-2"><h4 className="font-medium">Месячный лимит запросов</h4><HelpHint label="Месячный лимит">0 запрещает соответствующие сетевые запросы. Ошибки сети учитываются как попытки; кеш не расходует лимит. Это лимит запросов, не денежная сумма.</HelpHint></div><div className="grid grid-cols-2 gap-2"><label>Сетевых запросов в месяц<input type="number" min={0} max={100000} className="mt-1 w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" value={aiMonthly} onChange={e=>setAiMonthly(e.target.value)}/></label><label>Потенциально платных запросов в месяц<input type="number" min={0} max={10000} className="mt-1 w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" value={aiMonthlyPaid} onChange={e=>setAiMonthlyPaid(e.target.value)}/></label></div>
       <label className="block">Стиль пользователя<textarea className="mt-1 min-h-16 w-full rounded border border-[var(--border)] bg-[var(--input)] p-2" maxLength={1000} value={aiStyle} onChange={e=>setAiStyle(e.target.value)} placeholder="Например: кратко, деловой тон, без канцелярита"/></label>
       </fieldset>
       <div className="flex flex-wrap items-center gap-2"><button type="button" disabled={aiSaving||!aiDirty||!aiSaved} className={primary} onClick={()=>void saveAi()}>{aiSaving?"Сохранение…":"Сохранить настройки AI"}</button>{aiDirty&&<button type="button" disabled={aiSaving} className={action} onClick={()=>{if(aiSaved)applyAi(aiSaved);}}>Отменить изменения</button>}</div>
       {aiUsageText&&<details className="text-[11px] text-[var(--muted)]"><summary className="cursor-pointer">Статистика использования</summary><p className="mt-2">{aiUsageText}</p><button type="button" className="mt-1 underline" onClick={()=>void refreshAiUsage()}>Обновить</button></details>}
      </div>
      {crmNotice&&<p role="status" className="mt-2 text-xs text-[var(--muted)]">{crmNotice}</p>}
     </div>}

     {section==="storage"&&<div>
      <h3 className="text-base font-semibold">Место на диске</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Локальная база SQLite. Статистика не изменяет письма на сервере.</p>
      {usage&&<div className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
        <div className="grid grid-cols-2 gap-3"><div><p className="text-xs text-[var(--muted)]">Занято базой и копиями</p><p className="text-xl font-semibold">{formatBytes(usage.database_bytes+usage.wal_bytes+usage.backups_bytes)}</p></div><div><p className="text-xs text-[var(--muted)]">Свободные страницы базы</p><p className="text-xl font-semibold">{formatBytes(usage.reusable_bytes)}</p></div></div>
        <div className="my-3 flex h-3 overflow-hidden rounded-full bg-[var(--hover)]" aria-hidden="true">
          {[[Math.max(0,usage.database_bytes-usage.reusable_bytes)+usage.wal_bytes,"var(--accent)"],[usage.reusable_bytes,"#eab308"],[usage.backups_bytes,"#94a3b8"]].map(([bytes,color],i)=><div key={i} style={{width:100*Number(bytes)/Math.max(1,usage.database_bytes+usage.wal_bytes+usage.backups_bytes)+"%",background:String(color)}}/>)}
        </div>
        <div className="space-y-1 text-xs">{[["Рабочие данные",Math.max(0,usage.database_bytes-usage.reusable_bytes)+usage.wal_bytes],["Свободные страницы",usage.reusable_bytes],["Резервные копии",usage.backups_bytes]].map(([label,bytes])=><div key={label} className="flex justify-between"><span>{label}</span><span>{formatBytes(Number(bytes))}</span></div>)}</div>
        <p className="mt-2 text-xs text-[var(--muted)]">Уплотнение может освободить часть свободных страниц и уменьшить журнал. Резервные копии не удаляются. Фактический результат зависит от состояния базы.</p>
        <button type="button" disabled={usageLoading||compacting||(usage.reusable_bytes===0&&usage.wal_bytes===0)} onClick={()=>setCompactConfirm(true)} className={primary+" mt-3"}>{compacting?"Уплотнение…":"Уплотнить базу"}</button>
      </div>}
      <StorageBackupPanel formatBytes={formatBytes} onChanged={()=>void refreshUsage()} />
      {usage&&<details className="mb-3"><summary className="cursor-pointer py-2 text-sm font-medium">Подробная статистика SQLite</summary>
       <div className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
        <h4 className="mb-2 text-sm font-medium">Физический объём</h4>
        {([["Файл базы данных",usage.database_bytes],["Журнал WAL (отдельно)",usage.wal_bytes],["Страницы SQLite",usage.page_size*usage.page_count],["Свободные страницы SQLite",usage.reusable_bytes],["Резервные копии (файлов: "+usage.backup_files+")",usage.backups_bytes]] as const).map(([label,bytes])=><div key={label} className="flex justify-between gap-3 border-b border-[var(--border)] py-2 text-sm"><span>{label}</span><span className="shrink-0">{formatBytes(bytes)}</span></div>)}
        <p className="mt-2 text-xs text-[var(--muted)]">Страниц: {usage.page_count}, свободных: {usage.free_pages}, размер страницы: {usage.page_size} Б. WAL учитывается отдельно и не входит в файл базы.</p>
       </div>
       <div className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
        <h4 className="mb-2 text-sm font-medium">Разбивка по таблицам и индексам (dbstat)</h4>
        {usage.dbstat_available?<>
         {usage.categories.map(category=><div key={category.id} className="flex justify-between gap-3 border-b border-[var(--border)] py-2 text-sm"><span>{category.label}</span><span className="shrink-0">{formatBytes(category.bytes)}</span></div>)}
         {([["Таблицы SQLite (физически)",usage.physical_tables_bytes],["Индексы SQLite (физически)",usage.physical_indexes_bytes],["Таблица mail_messages",usage.mail_messages_table_bytes],["Индекс идентичности оригиналов",usage.mail_identity_index_bytes],["document_archive",usage.document_archive_bytes],["AI-кэш и журнал",usage.ai_cache_bytes]] as const).map(([label,bytes])=><div key={label} className="flex justify-between gap-3 border-b border-[var(--border)] py-2 text-sm"><span>{label}</span><span className="shrink-0">{formatBytes(bytes)}</span></div>)}
         <p className="mt-2 text-xs text-[var(--muted)]">Физический объём страниц по категориям: {formatBytes(usage.physical_total_bytes)}. Каждая страница отнесена к одной категории; WAL не входит.</p>
        </>:<p role="status" className="text-xs text-[var(--warning)]">Разбивка по таблицам недоступна в этой сборке SQLite: {usage.dbstat_message??"модуль dbstat не отвечает"}. Нулевые значения не подставляются; физический объём и свободные страницы показаны выше.</p>}
       </div>
       <div className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
        <h4 className="mb-2 text-sm font-medium">Логический объём данных</h4>
        {([["Заголовки и локальный индекс",usage.logical.headers_bytes],["Текст и HTML писем",usage.logical.bodies_bytes],["Оригиналы EML",usage.logical.eml_bytes],["Вложения и общие бинарные данные",usage.logical.attachments_bytes],["Сегменты писем и цитаты",usage.logical.segments_bytes],["Черновики и исходящие",usage.logical.drafts_outbox_bytes],["Настройки, шаблоны, подписи, правила",usage.logical.settings_templates_bytes]] as const).map(([label,bytes])=><div key={label} className="flex justify-between gap-3 border-b border-[var(--border)] py-2 text-sm"><span>{label}</span><span className="shrink-0">{formatBytes(bytes)}</span></div>)}
        <div className="flex justify-between gap-3 py-2 text-sm font-medium"><span>Итого логический объём</span><span className="shrink-0">{formatBytes(usage.logical.total_bytes)}</span></div>
        <p className="mt-2 text-xs text-[var(--muted)]">Логический объём — выбранные поля и уникальные бинарные данные без страниц SQLite, индексов и служебных накладных расходов.</p>
       </div>
       <div className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
        <h4 className="mb-2 text-sm font-medium">Очистка локальных копий</h4>
        <p className="text-xs text-[var(--muted)]">{usage.reclaim_reason}</p>
        <button type="button" disabled className="mt-3 cursor-not-allowed rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs opacity-50">Очистка отключена</button>
       </div>
      </details>}
      {usageError&&<p role="alert" className="mt-3 text-xs text-[var(--error)]">{usageError}</p>}
      <div className="mt-4 flex flex-wrap gap-2">
       <button type="button" disabled={usageLoading||compacting} onClick={()=>void refreshUsage()} className={primary}>{usageLoading?"Загрузка…":"Обновить статистику"}</button>
      </div>
      {compactConfirm&&<div className="mt-3 rounded-[var(--radius-md)] border border-[var(--border)] p-3 text-xs">Сжатие освобождает неиспользуемые страницы, не удаляя письма и файлы. Может потребоваться дополнительное свободное место на диске. Сжатие выполняется только по явному действию.<div className="mt-3 flex gap-3"><button type="button" disabled={compacting} onClick={()=>{setCompactConfirm(false);void compact();}} className="text-[var(--accent)]">Подтвердить</button><button type="button" onClick={()=>setCompactConfirm(false)}>Отмена</button></div></div>}
      {compactNotice&&<p role="status" className="mt-3 text-xs text-[var(--text)]">{compactNotice}</p>}
     </div>}

     {section==="diagnostics"&&<div>
      <h3 className="text-base font-semibold">Диагностика</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Состояние почты, целостность базы и журнал исходящих операций. Данные не отправляются на сервер.</p>
      <div className="mb-4 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
       <div className="flex items-center gap-2 text-sm font-medium"><span className={`h-2.5 w-2.5 rounded-full ${mailStatus?.state==="attention"?"bg-[var(--error)]":mailStatus?.state==="synced"?"bg-[var(--success)]":mailStatus?.state==="local"||mailStatus?.state==="unknown"?"bg-[var(--muted)]":"bg-[var(--accent)]"}`}/>{mailStatus?.label??"Состояние неизвестно"}</div>
       {mailStatus?.detail&&<p className="mt-1 text-xs text-[var(--muted)]">{mailStatus.detail}</p>}
       <p className="mt-2 text-xs text-[var(--muted)]">Аккаунтов: {accounts.length} · подключено: {active.length} · папок в синхронизации: {syncProgress.filter(p=>p.status==="syncing").length}</p>
       {onOpenJournal&&<button type="button" onClick={()=>{onClose();onOpenJournal();}} className={primary+" mt-3"}>Открыть журнал отправки</button>}
      </div>
      <details className="mb-4 rounded border border-[var(--border)] p-3"><summary className="cursor-pointer text-sm font-medium">Производительность и технические показатели</summary><PerformanceDiagnostics/></details>
      {syncProgress.filter(p=>p.status==="error").length>0&&<div className="mb-4 rounded-[var(--radius-md)] border border-[var(--error)]/40 bg-[var(--error-bg)] p-3 text-xs">Ошибки синхронизации: {syncProgress.filter(p=>p.status==="error").map(p=>`${p.account} / ${folderDisplayName(p.folder)}`).join("; ")}</div>}
      <div className="mb-4 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
       <div className="flex flex-wrap items-center justify-between gap-2"><h4 className="text-sm font-medium">Проверка базы данных</h4><button type="button" disabled={diagnosticsLoading} onClick={()=>void refreshDiagnostics()} className={primary}>{diagnosticsLoading?"Проверка…":"Проверить базу"}</button></div>
       <p className="mt-2 text-xs text-[var(--muted)]">Выполняется только чтение: quick_check, foreign_key_check, подсчёт записей и проверка составных ключей. Проверка запускается по запросу.</p>
       {diagnosticsError&&<p role="alert" className="mt-2 text-xs text-[var(--error)]">{diagnosticsError}</p>}
       {diagnostics&&<div className="mt-3 space-y-3 text-xs">
        <div><p className={`font-medium ${diagnostics.quick_check_ok?"text-[var(--success)]":"text-[var(--error)]"}`}>Целостность базы: {diagnostics.quick_check_ok?"нарушений не найдено":"обнаружены проблемы"}</p>{!diagnostics.quick_check_ok&&<ul className="mt-1 list-disc pl-5 text-[var(--muted)]">{diagnostics.quick_check.slice(0,10).map((line,i)=><li key={i} className="break-all">{line}</li>)}</ul>}</div>
        <p>Нарушения внешних ключей: {diagnostics.foreign_key_violations}{diagnostics.foreign_key_samples.length>0&&<> · примеры: {diagnostics.foreign_key_samples.slice(0,5).map(v=>`${v.table}→${v.parent}`).join(", ")}</>}</p>
        <div><p className="font-medium">Несопоставленные записи по составным ключам</p>{diagnostics.composite_key_issues.filter(i=>i.count>0).length===0?<p className="mt-1 text-[var(--muted)]">Не найдено.</p>:<ul className="mt-1 space-y-1">{diagnostics.composite_key_issues.filter(i=>i.count>0).map(i=><li key={i.id} className="flex justify-between gap-3"><span>{i.label}</span><span className="shrink-0">{i.count}</span></li>)}</ul>}</div>
        <p>Дубли оригиналов (raw_messages, совпадающие с mail_messages): {diagnostics.duplicate_originals}</p>
        <div className="grid gap-1 rounded border border-[var(--border)] p-2"><p className="font-medium">Оригиналы и вложения</p><p>mail_messages: {diagnostics.originals.mail_messages} ({formatBytes(diagnostics.originals.mail_messages_bytes)}) · raw_messages: {diagnostics.originals.raw_messages} ({formatBytes(diagnostics.originals.raw_messages_bytes)})</p><p>mail_locations: {diagnostics.originals.mail_locations} · без оригинала: {diagnostics.originals.missing_originals_by_location}</p><p>Вложения локально: {diagnostics.attachments.attachments} ({formatBytes(diagnostics.attachments.attachments_bytes)}) · без письма: {diagnostics.attachments.orphan_attachments}</p><p>MIME на сервере: {diagnostics.attachments.remote_parts} · вложений: {diagnostics.attachments.remote_attachments} · без заголовка: {diagnostics.attachments.remote_parts_missing_header}</p></div>
        <div className="grid gap-1 rounded border border-[var(--border)] p-2"><p className="font-medium">Черновики, очередь отправки и MOVE</p><p>Черновики: {diagnostics.drafts_outbox.drafts_total} (с операцией: {diagnostics.drafts_outbox.drafts_linked}, без операции: {diagnostics.drafts_outbox.drafts_unlinked})</p><p>Операции: {diagnostics.drafts_outbox.operations_total}{diagnostics.drafts_outbox.operations_by_status.length>0&&<> · {diagnostics.drafts_outbox.operations_by_status.map(s=>`${s.status}: ${s.count}`).join(", ")}</>} · неизвестных статусов: {diagnostics.drafts_outbox.unknown_operations}</p><p>SMTP-конверты: {diagnostics.drafts_outbox.smtp_envelopes} · без операции: {diagnostics.drafts_outbox.orphan_smtp_envelopes} · sent_links: {diagnostics.drafts_outbox.sent_links} · несопоставленных: {diagnostics.drafts_outbox.orphan_sent_links}</p><p>move_jobs: {diagnostics.moves.move_jobs_by_phase.length>0?diagnostics.moves.move_jobs_by_phase.map(s=>`${s.status}: ${s.count}`).join(", "):"0"} · готовых: {diagnostics.moves.ready_moves} · без local_mail: {diagnostics.moves.orphan_move_jobs}</p><p>pending_mail_moves: {diagnostics.moves.pending_mail_moves} · без оригинала: {diagnostics.moves.pending_moves_missing_message} · без local_mail: {diagnostics.moves.pending_moves_missing_local_mail}</p><p>legacy_moves: {diagnostics.moves.legacy_moves} · missing_mail_locations: {diagnostics.moves.missing_mail_locations}</p></div>
        {diagnostics.processing_jobs.length>0&&<div className="grid gap-1 rounded border border-[var(--border)] p-2"><p className="font-medium">Задачи обработки</p><p>{diagnostics.processing_jobs.map(s=>`${s.status}: ${s.count}`).join(", ")}</p></div>}
        <details><summary className="cursor-pointer font-medium">Счётчики таблиц ({diagnostics.counts.length})</summary><div className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1 sm:grid-cols-3">{diagnostics.counts.map(c=><div key={c.table} className="flex justify-between gap-2"><span className="truncate text-[var(--muted)]" title={c.table}>{c.table}</span><span>{c.rows}</span></div>)}</div></details>
       </div>}
      </div>
     </div>}
    </section>
   </div>
  </div>
 </dialog>;
}
