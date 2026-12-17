"use client";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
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
  Check,
} from "lucide-react";
import SmtpSettings from "./SmtpSettings";
import SignatureSettings from "./SignatureSettings";
import { TemplatesPanel } from "./TemplatesModal";
import { RulesPanel } from "./RulesModal";
import { folderDisplayName } from "./folderNames";
import type { ImapConfig } from "./ConnectModal";
import type { Label } from "./workspaceTypes";
import type { MailStatus } from "./Sidebar";
import { useDialogs } from "./Dialogs";

type StorageUsage={database_bytes:number;wal_bytes:number;reusable_bytes:number;raw_bytes:number;attachment_bytes:number;reclaimable_messages:number;reclaimable_bytes:number};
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
  | "storage"
  | "diagnostics";

const TABS: { id: SettingsTab; label: string; Icon: typeof Mail }[] = [
  { id: "general", label: "Основные", Icon: Settings },
  { id: "appearance", label: "Оформление", Icon: Palette },
  { id: "workspace", label: "Рабочее пространство", Icon: LayoutDashboard },
  { id: "accounts", label: "Аккаунты", Icon: UserRound },
  { id: "signatures", label: "Подписи", Icon: PenLine },
  { id: "templates", label: "Шаблоны", Icon: FileText },
  { id: "rules", label: "Правила сортировки", Icon: SlidersHorizontal },
  { id: "labels", label: "Метки", Icon: Tag },
  { id: "sync", label: "Синхронизация", Icon: RefreshCw },
  { id: "processing", label: "Обработка данных", Icon: FolderCog },
  { id: "integrations", label: "Интеграции", Icon: Plug },
  { id: "storage", label: "Хранилище", Icon: Database },
  { id: "diagnostics", label: "Диагностика", Icon: Activity },
];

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
  onClose:()=>void;
  onAdd:()=>void;
  onEdit:(a:ImapConfig)=>void;
  onRemove:(login:string)=>void;
  initialTab?:SettingsTab;
  labels?:Label[];
  onCreateLabel?:(name:string,color:string)=>Promise<Label|void>;
  onUpdateLabel?:(label:Label)=>Promise<void>;
  onTemplatesChanged?:()=>void;
  onRulesChanged?:()=>void;
  selectedIds?:number[];
  mailStatus?:MailStatus;
  onOpenJournal?:()=>void;
};

export default function SettingsModal({
  theme,onThemeSaved,syncProgress,defaultView,onDefaultViewSaved,open,folders,accounts,active,onProcessingSaved,onClose,onAdd,onEdit,onRemove,
  initialTab="general",labels=[],onCreateLabel,onUpdateLabel,onTemplatesChanged,onRulesChanged,selectedIds=[],mailStatus,onOpenJournal,
}:Props){
 const dialogs=useDialogs();
 const [section,setSection]=useState<SettingsTab>(initialTab);
 const [token,setToken]=useState("");
 const [crmNotice,setCrmNotice]=useState("");
 const navRef=useRef<HTMLElement>(null);
 const [signatureAccount,setSignatureAccount]=useState("");
 useEffect(()=>{if(open){setSection(initialTab);setSignatureAccount(accounts[0]?.login??"");}}, [open,initialTab,accounts]);
 useEffect(()=>{if(open)void invoke<string|null>("load_setting",{key:"dadata-token"}).then(v=>setToken(v??"")).catch(()=>{});},[open]);
 const [viewError,setViewError]=useState("");
 const [viewSaving,setViewSaving]=useState(false);
 const [usage,setUsage]=useState<StorageUsage|null>(null);
 const [usageError,setUsageError]=useState("");
 const [usageLoading,setUsageLoading]=useState(false);
 const [compacting,setCompacting]=useState(false);
 const [reclaiming,setReclaiming]=useState(false);
 const [reclaimNotice,setReclaimNotice]=useState("");
 const [compactNotice,setCompactNotice]=useState("");

 const [selected,setSelected]=useState<ProcessingFolder[]>([]);
 const [savedProcessing,setSavedProcessing]=useState<ProcessingFolder[]>([]);
 const [ready,setReady]=useState(false);
 const [saving,setSaving]=useState(false);
 const [error,setError]=useState("");
 const processingDirty=JSON.stringify(selected)!==JSON.stringify(savedProcessing);

 const [contactWidth,setContactWidth]=useState(380);
 const [contactPinned,setContactPinned]=useState(false);
 const [workspaceSaved,setWorkspaceSaved]=useState({width:380,pinned:false});
 const [workspaceNotice,setWorkspaceNotice]=useState("");
 const workspaceDirty=contactWidth!==workspaceSaved.width||contactPinned!==workspaceSaved.pinned;

 const [newLabelName,setNewLabelName]=useState("");
 const [newLabelColor,setNewLabelColor]=useState("#5271ff");
 const [labelNotice,setLabelNotice]=useState("");
 const [templatesDirty,setTemplatesDirty]=useState(false);
 const [rulesDirty,setRulesDirty]=useState(false);
 const [panelResetKey,setPanelResetKey]=useState(0);

 const refreshUsage=async()=>{setUsageLoading(true);setUsageError("");try{setUsage(await invoke<StorageUsage>("storage_usage"));}catch{setUsageError("Не удалось получить статистику хранилища");}finally{setUsageLoading(false);}};
 const compact=async()=>{setCompacting(true);setUsageError("");setCompactNotice("");try{await invoke("compact_storage");setCompactNotice("Сжатие базы завершено");await refreshUsage();}catch{setUsageError("Не удалось завершить сжатие. Проверьте свободное место и повторите позже.");}finally{setCompacting(false);}};
 const reclaim=async()=>{setReclaiming(true);setUsageError("");setReclaimNotice("");try{const count=await invoke<number>("reclaim_storage");setReclaimNotice("Удалено локальных копий: "+count+". Остальные данные сохранены.");}catch{setReclaimNotice("Очистка прервана. Часть проверенных копий могла быть удалена локально.");}finally{await refreshUsage();setReclaiming(false);}};

 useEffect(()=>{if(!open)return;let activeFlag=true;setReady(false);setError("");void invoke<string|null>("load_setting",{key:"processing-folders"}).then(raw=>{if(activeFlag){const rows=raw?JSON.parse(raw):[];setSelected(rows);setSavedProcessing(rows);setReady(true);}}).catch(()=>{if(activeFlag)setError("Не удалось загрузить настройки обработки");});return()=>{activeFlag=false;};},[open]);
 useEffect(()=>{
  if(!open)return;let activeFlag=true;
  void Promise.all([invoke<string|null>("load_setting",{key:"contact-panel-width"}),invoke<string|null>("load_setting",{key:"contact-panel-pinned"})]).then(([w,p])=>{
   if(!activeFlag)return;
   const n=Number(w);const width=n>=220&&n<=440?n:380;const pinned=p==="true";
   setContactWidth(width);setContactPinned(pinned);setWorkspaceSaved({width,pinned});setWorkspaceNotice("");
  }).catch(()=>{});
  return()=>{activeFlag=false;};
 },[open]);
 const saveProcessing=async()=>{setSaving(true);setError("");try{await invoke("save_setting",{key:"processing-folders",payload:JSON.stringify(selected)});onProcessingSaved(selected);setSavedProcessing(selected);}catch{setError("Не удалось сохранить настройки");}finally{setSaving(false);}};
 const saveWorkspace=async()=>{setSaving(true);setWorkspaceNotice("");try{await Promise.all([invoke("save_setting",{key:"contact-panel-width",payload:String(contactWidth)}),invoke("save_setting",{key:"contact-panel-pinned",payload:String(contactPinned)})]);setWorkspaceSaved({width:contactWidth,pinned:contactPinned});setWorkspaceNotice("Сохранено. Ширина карточки применится после перезапуска или изменения размера.");}catch{setWorkspaceNotice("Не удалось сохранить настройки");}finally{setSaving(false);}};
 const resetLayout=async()=>{setSaving(true);setWorkspaceNotice("");try{await invoke("save_setting",{key:"panel-layout",payload:JSON.stringify([13,29,58])});setWorkspaceNotice("Размеры панелей сброшены к значениям по умолчанию и применятся при следующем запуске.");}catch{setWorkspaceNotice("Не удалось сбросить размеры панелей");}finally{setSaving(false);}};

 const ref=useRef<HTMLDialogElement>(null);
 const [confirmRemove,setConfirmRemove]=useState<string|null>(null);
 const [reclaimConfirm,setReclaimConfirm]=useState(false);
 const [compactConfirm,setCompactConfirm]=useState(false);
 const dirty=processingDirty||workspaceDirty||templatesDirty||rulesDirty;
 const discardChanges=()=>{
  setSelected(savedProcessing);
  setContactWidth(workspaceSaved.width);setContactPinned(workspaceSaved.pinned);
  setTemplatesDirty(false);setRulesDirty(false);setPanelResetKey(k=>k+1);
 };
 const requestClose=async()=>{
  if(dirty&&!await dialogs.confirm({title:"Закрыть настройки?",message:"Есть несохранённые изменения. Закрыть без сохранения?",confirmLabel:"Закрыть без сохранения",danger:true}))return;
  discardChanges();
  onClose();
 };
 const selectSection=async(next:SettingsTab)=>{
  if(next===section)return;
  if(dirty&&!await dialogs.confirm({title:"Перейти в другой раздел?",message:"Несохранённые изменения будут потеряны.",confirmLabel:"Перейти без сохранения",danger:true}))return;
  discardChanges();
  setSection(next);
  if(next==="storage")void refreshUsage();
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

 useEffect(()=>{const d=ref.current;if(open&&!d?.open)d?.showModal();else if(!open&&d?.open)d.close();},[open]);
 const action="flex items-center gap-2 rounded-md px-3 py-2 text-xs text-[var(--text)] hover:bg-[var(--hover)]";
 const input="w-full rounded-[var(--radius-sm)] border border-[var(--border)] bg-[var(--input)] px-2 py-1.5 text-sm text-[var(--text)]";
 const primary="rounded-[var(--radius-sm)] bg-[var(--accent)] px-3 py-1.5 text-xs text-[var(--on-accent)] hover:bg-[var(--accent-hover)] disabled:opacity-50";

 return <dialog ref={ref} aria-label="Настройки Barabachka" onCancel={e=>{e.preventDefault();void requestClose();}} className="m-auto h-[min(780px,calc(100dvh-32px))] w-[min(1040px,calc(100vw-32px))] overflow-hidden rounded-[var(--radius-dialog)] border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--text)] shadow-[var(--elevation-lg)] backdrop:bg-black/65">
  <div className="flex h-full min-h-0 flex-col">
   <header className="flex shrink-0 items-center gap-3 border-b border-[var(--border)] bg-[var(--surface)] px-5 py-3">
    <Settings size={18} className="text-[var(--muted)]"/>
    <h2 className="flex-1 text-sm font-semibold">Настройки Barabachka</h2>
    {dirty&&<span className="rounded-full bg-[var(--warning-bg)] px-2 py-0.5 text-[11px] text-[var(--warning)]">Есть несохранённые изменения</span>}
    <button type="button" aria-label="Закрыть настройки" title="Закрыть (Escape)" onClick={()=>void requestClose()} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"><X size={18}/></button>
   </header>
   <div className="grid min-h-0 flex-1 grid-cols-[150px_minmax(0,1fr)] md:grid-cols-[200px_minmax(0,1fr)]">
    <nav ref={navRef} role="tablist" aria-label="Разделы настроек" aria-orientation="vertical" className="min-h-0 overflow-y-auto border-r border-[var(--border)] bg-[var(--sidebar)] p-2">
     {TABS.map(({id,label,Icon})=><button key={id} type="button" role="tab" data-tab={id} id={`settings-tab-${id}`} aria-selected={section===id} aria-controls={`settings-panel-${id}`} tabIndex={section===id?0:-1} onClick={()=>void selectSection(id)} onKeyDown={onTabKeyDown} className={`mb-0.5 flex w-full items-center gap-2 rounded-[var(--radius-sm)] px-2.5 py-2 text-left text-[13px] ${section===id?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--text-secondary)] hover:bg-[var(--hover)]"}`}><Icon size={15} className="shrink-0 opacity-80"/><span className="truncate">{label}</span></button>)}
    </nav>
    <section role="tabpanel" id={`settings-panel-${section}`} aria-labelledby={`settings-tab-${section}`} className="min-h-0 overflow-y-auto p-5">

     {section==="general"&&<div>
      <h3 className="text-base font-semibold">Основные</h3>
      <label className="mt-5 block max-w-sm text-sm">Режим просмотра по умолчанию
       <select disabled={viewSaving} value={defaultView} className={input+" mt-2"} onChange={async e=>{const mode=e.target.value as "mail"|"dialog";setViewSaving(true);setViewError("");try{await invoke("save_setting",{key:"default-mail-view",payload:mode});onDefaultViewSaved(mode);}catch{setViewError("Не удалось сохранить настройку");}finally{setViewSaving(false);}}}>
        <option value="mail">Письмо</option><option value="dialog">Диалог</option>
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
      <label className="mt-4 flex items-center gap-2 text-sm"><input type="checkbox" checked={contactPinned} onChange={e=>setContactPinned(e.target.checked)}/>Закреплять карточку клиента при открытии</label>
      <label className="mt-4 block text-sm">Ширина карточки клиента: {contactWidth} px
       <input type="range" min={220} max={440} step={10} value={contactWidth} onChange={e=>setContactWidth(Number(e.target.value))} className="mt-2 w-full accent-[var(--accent)]"/>
      </label>
      <div className="mt-4 flex flex-wrap gap-2">
       <button type="button" disabled={saving||!workspaceDirty} onClick={()=>void saveWorkspace()} className={primary}>Сохранить</button>
       <button type="button" disabled={saving} onClick={()=>void resetLayout()} className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50">Сбросить размеры панелей</button>
      </div>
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
       {open&&<SmtpSettings key={JSON.stringify([a.host,a.port,a.login])} account={a} folders={folders.filter(f=>f.account===a.login)} showSignatures={false}/>}
       {confirmRemove===a.login&&<div className="mt-2 rounded border border-[var(--error)]/40 bg-[var(--error-bg)] p-3 text-xs">Удалить аккаунт из приложения? Письма на сервере останутся.<div className="mt-2 flex gap-3"><button className="text-[var(--error)]" onClick={()=>{onRemove(a.login);setConfirmRemove(null);}}>Удалить</button><button onClick={()=>setConfirmRemove(null)}>Отмена</button></div></div>}
      </article>)}
      <button onClick={onAdd} className="flex w-full items-center justify-center gap-2 rounded-[var(--radius-md)] bg-[var(--accent)] p-3 text-sm text-[var(--on-accent)] hover:bg-[var(--accent-hover)]"><Plus size={16}/>Добавить аккаунт</button>
     </div>}

     {section==="signatures"&&<div>
      <h3 className="text-base font-semibold">Подписи</h3>
      <p className="mb-3 mt-1 text-xs text-[var(--muted)]">HTML и обычный текст, отдельные варианты для нового письма, ответа и пересылки.</p>
      {accounts.length===0?<p className="text-sm text-[var(--muted)]">Сначала добавьте почтовый аккаунт.</p>:<>
       <label className="mb-2 block max-w-sm text-xs text-[var(--muted)]">Аккаунт
        <select value={signatureAccount} onChange={e=>setSignatureAccount(e.target.value)} className={input+" mt-1"}>{accounts.map(a=><option key={a.login} value={a.login}>{a.login}</option>)}</select>
       </label>
       {accounts.filter(a=>a.login===signatureAccount).map(a=>{const key="smtp:"+JSON.stringify([a.host,a.port,a.login]);return <SignatureSettings key={key} accountKey={key} login={a.login}/>;})}
      </>}
     </div>}

     {section==="templates"&&<TemplatesPanel key={`templates-${panelResetKey}`} onChanged={onTemplatesChanged} onDirtyChange={setTemplatesDirty}/>}
     {section==="rules"&&<RulesPanel key={`rules-${panelResetKey}`} labels={labels} folders={Array.from(new Set(folders.filter(f=>!f.attributes.some(a=>/noselect|trash|archive/i.test(a))&&!/(^|[/.])(trash|deleted|deleted items|archive|archives|корзина|удаленные|удалённые|архив)$/i.test(folderDisplayName(f.name,f.attributes,f.delimiter))).map(f=>f.name)))} selectedIds={selectedIds} onChanged={onRulesChanged} onDirtyChange={setRulesDirty}/>}

     {section==="labels"&&<div className="max-w-lg">
      <h3 className="text-base font-semibold">Метки</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Метки хранятся локально и не изменяют письма на сервере.</p>
      <form className="mb-4 flex flex-wrap items-center gap-2" onSubmit={async e=>{e.preventDefault();const name=newLabelName.trim();if(!name||!onCreateLabel)return;try{await onCreateLabel(name,newLabelColor);setNewLabelName("");setLabelNotice("Метка создана");}catch(err){setLabelNotice("Не удалось создать метку: "+String(err));}}}>
       <input aria-label="Название новой метки" value={newLabelName} onChange={e=>setNewLabelName(e.target.value)} placeholder="Название метки" className={input+" min-w-0 flex-1"}/>
       <input type="color" aria-label="Цвет новой метки" value={newLabelColor} onChange={e=>setNewLabelColor(e.target.value)} className="h-8 w-8 cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"/>
       <button type="submit" disabled={!newLabelName.trim()} className={primary}>Создать</button>
      </form>
      {labels.length===0?<p className="text-sm text-[var(--muted)]">Меток пока нет.</p>:<div className="divide-y divide-[var(--border)] rounded-[var(--radius-md)] border border-[var(--border)]">
       {labels.map(l=><div key={l.id} className="flex items-center gap-2 p-2 text-sm">
        <span className="h-3 w-3 shrink-0 rounded-full" style={{background:l.color}}/>
        <span className="min-w-0 flex-1 truncate">{l.name}</span>
        <button type="button" title="Изменить метку" aria-label={"Изменить метку "+l.name} onClick={async()=>{if(!onUpdateLabel)return;const name=(await dialogs.promptText({title:"Название метки",label:"Название",initialValue:l.name,confirmLabel:"Далее"})??"").trim();if(!name)return;const color=(await dialogs.promptText({title:"Цвет метки",label:"HEX-цвет",initialValue:l.color,confirmLabel:"Сохранить",validate:value=>/^#[0-9a-fA-F]{6}$/.test(value.trim())?null:"Укажите цвет в формате #RRGGBB"})??"").trim();if(!color)return;try{await onUpdateLabel({...l,name,color});setLabelNotice("Метка обновлена");}catch(err){setLabelNotice("Не удалось изменить метку: "+String(err));}}} className={action}><Pencil size={14}/>Изменить</button>
       </div>)}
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
      <p className="mb-5 mt-1 text-xs text-[var(--muted)]">Выберите режим хранения для каждой папки. Только индекс — без автоматической загрузки файлов.</p>
      {accounts.map(a=>{const account=JSON.stringify([a.host,a.port,a.login]);const names=Array.from(new Set(["INBOX",...folders.filter(f=>f.account===a.login&&!f.attributes.some(x=>x.toLowerCase().includes("noselect"))).map(f=>f.name)]));return <article key={account} className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4"><h4 className="mb-3 text-sm font-medium">{a.login}</h4>{names.map(folder=><label key={folder} className="flex items-center gap-2 py-1 text-sm text-[var(--text)]"><span className="min-w-0 flex-1 break-all">{folderDisplayName(folder)}</span><select className="max-w-[210px] rounded-md border border-[var(--border)] bg-[var(--input)] p-2 text-xs" disabled={!ready||saving} value={selected.find(f=>f.account===account&&f.folder===folder)?.mode??(selected.some(f=>f.account===account&&f.folder===folder)?"process":"index")} onChange={e=>{const mode=e.target.value;setSelected(old=>{const rest=old.filter(f=>f.account!==account||f.folder!==folder);return mode==="store"||mode==="process"?[...rest,{account,folder,mode}]:rest;});}}><option value="index">Только индекс</option><option value="store">Хранение файлов</option><option value="process">Хранение и обработка</option></select></label>)}</article>})}
      {error&&<p role="alert" className="mb-3 text-xs text-[var(--error)]">{error}</p>}
      <button type="button" disabled={!ready||saving||!processingDirty} onClick={()=>void saveProcessing()} className={primary}>{saving?"Сохранение…":"Сохранить"}</button>
     </div>}

     {section==="integrations"&&<div className="max-w-md">
      <h3 className="text-base font-semibold">Интеграции</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">DaData используется для определения организаций по ИНН. Ключ хранится локально.</p>
      <label className="block text-sm">API-ключ DaData<input type="password" autoComplete="off" className={input+" mt-2"} value={token} onChange={e=>setToken(e.target.value)}/></label>
      <button type="button" className={primary+" mt-3"} onClick={async()=>{try{await invoke("save_setting",{key:"dadata-token",payload:token.trim()});setCrmNotice("Сохранено");}catch(e){setCrmNotice(String(e));}}}>Сохранить</button>
      {crmNotice&&<p role="status" className="mt-2 text-xs text-[var(--muted)]">{crmNotice}</p>}
     </div>}

     {section==="storage"&&<div>
      <h3 className="text-base font-semibold">Хранилище</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Локальная база SQLite. Статистика не изменяет письма на сервере.</p>
      {usage&&<div className="rounded-[var(--radius-md)] border border-[var(--border)] p-4">{([["Файл базы данных",usage.database_bytes],["Журнал WAL",usage.wal_bytes],["Свободные страницы SQLite",usage.reusable_bytes],["Оригиналы писем",usage.raw_bytes],["Вложения",usage.attachment_bytes],["Потенциально доступно для очистки",usage.reclaimable_bytes]] as const).map(([label,bytes])=><div key={label} className="flex justify-between gap-3 border-b border-[var(--border)] py-2 text-sm"><span>{label}</span><span className="shrink-0">{formatBytes(bytes)}</span></div>)}<p className="mt-3 text-xs text-[var(--muted)]">Кандидатов на очистку: {usage.reclaimable_messages}. Очистка выполняется партиями до 20 писем.</p></div>}
      {usageError&&<p role="alert" className="mt-3 text-xs text-[var(--error)]">{usageError}</p>}
      <div className="mt-4 flex flex-wrap gap-2">
       <button type="button" disabled={usageLoading||compacting||reclaiming} onClick={()=>void refreshUsage()} className={primary}>{usageLoading?"Загрузка…":"Обновить статистику"}</button>
       <button type="button" disabled={usageLoading||compacting||reclaiming||!usage} onClick={()=>{setReclaimConfirm(false);setCompactConfirm(true);}} className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50">{compacting?"Сжатие…":"Сжать базу"}</button>
       <button type="button" disabled={usageLoading||compacting||reclaiming||!usage?.reclaimable_messages} onClick={()=>{setCompactConfirm(false);setReclaimConfirm(true);}} className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50">{reclaiming?"Проверка IMAP…":"Очистить локальные копии"}</button>
      </div>
      {compactConfirm&&<div className="mt-3 rounded-[var(--radius-md)] border border-[var(--border)] p-3 text-xs">Сжатие освобождает неиспользуемые страницы, не удаляя письма и файлы. Может потребоваться дополнительное свободное место на диске.<div className="mt-3 flex gap-3"><button type="button" disabled={compacting} onClick={()=>{setCompactConfirm(false);void compact();}} className="text-[var(--accent)]">Подтвердить</button><button type="button" onClick={()=>setCompactConfirm(false)}>Отмена</button></div></div>}
      {reclaimConfirm&&<div className="mt-3 rounded-[var(--radius-md)] border border-[var(--border)] p-3 text-xs">Будут проверены до 20 оригиналов на IMAP-сервере. Только совпадающие локальные копии без зависимых данных могут быть удалены. Проверка повторно скачивает оригиналы. Письма на сервере не удаляются.<div className="mt-3 flex gap-3"><button type="button" disabled={compacting||reclaiming||usageLoading} onClick={()=>{setReclaimConfirm(false);void reclaim();}} className="text-[var(--accent)]">Подтвердить очистку</button><button type="button" onClick={()=>setReclaimConfirm(false)}>Отмена</button></div></div>}
      {reclaimNotice&&<p role="status" className="mt-3 text-xs text-[var(--text)]">{reclaimNotice}</p>}
      {compactNotice&&<p role="status" className="mt-3 text-xs text-[var(--text)]">{compactNotice}</p>}
     </div>}

     {section==="diagnostics"&&<div>
      <h3 className="text-base font-semibold">Диагностика</h3>
      <p className="mb-4 mt-1 text-xs text-[var(--muted)]">Состояние почты и журнал исходящих операций. Данные не отправляются на сервер.</p>
      <div className="mb-4 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
       <div className="flex items-center gap-2 text-sm font-medium"><span className={`h-2.5 w-2.5 rounded-full ${mailStatus?.state==="attention"?"bg-[var(--error)]":mailStatus?.state==="synced"?"bg-[var(--success)]":mailStatus?.state==="local"||mailStatus?.state==="unknown"?"bg-[var(--muted)]":"bg-[var(--accent)]"}`}/>{mailStatus?.label??"Состояние неизвестно"}</div>
       {mailStatus?.detail&&<p className="mt-1 text-xs text-[var(--muted)]">{mailStatus.detail}</p>}
       <p className="mt-2 text-xs text-[var(--muted)]">Аккаунтов: {accounts.length} · подключено: {active.length} · папок в синхронизации: {syncProgress.filter(p=>p.status==="syncing").length}</p>
       {onOpenJournal&&<button type="button" onClick={()=>{onClose();onOpenJournal();}} className={primary+" mt-3"}>Открыть журнал отправки</button>}
      </div>
      {syncProgress.filter(p=>p.status==="error").length>0&&<div className="rounded-[var(--radius-md)] border border-[var(--error)]/40 bg-[var(--error-bg)] p-3 text-xs">Ошибки синхронизации: {syncProgress.filter(p=>p.status==="error").map(p=>`${p.account} / ${folderDisplayName(p.folder)}`).join("; ")}</div>}
     </div>}
    </section>
   </div>
  </div>
 </dialog>;
}
