"use client";
import {patchRow,isFreshArrival,retainEqualCounters} from "./pageState";
import {computeMailStatus} from "./mailStatus";
import {SEARCH_HISTORY_SETTING_KEY,addSearchHistory,parseSearchHistory,removeSearchHistory} from "./searchHistory";
import OutgoingJournal from "./components/OutgoingJournal";
import AiSearchPanel from "./components/AiSearchPanel";
import AnalyticsWorkspace, {type AnalyticsNavigationState} from "./components/AnalyticsWorkspace";
import ControlWorkspace, {type ControlNavigationState} from "./components/ControlWorkspace";
import {mailOrigin,originMatches,sourceWorkspace,SOURCE_LABEL,type MailOrigin} from "./sourceNavigation";
import { WORK_SCOPE_KEY, initialWorkManagerIds, activeWorkManagerIds, managerFilter, savedManagerFilter, indexMailMarkers, type WorkManager, type MailControlMarker } from "./workManagerScope";
import { TaskModal, type TaskSeed } from "./components/TasksPanel";
import { fetchFolderCounts, fetchFolderPage, fetchInboxPage } from "./mailPages";
import type { FolderCursor, InboxCursor, Page } from "./mailPages";
import { useMailPages } from "./useMailPages";
import { useWorkspace } from "./useWorkspace";
import { MailHydrationCache, applyMailHydration, createRefreshScheduler, mailCacheKey, releaseInactiveMailBody, releaseInactiveMailBodies } from "./mailHydration";
import { beginSentRefresh, canApplySentResponse, sentCopyReplacePredicate, mergeSentCopies, handoffLocalSentCopy, handoffSelectedId } from "./sentState";
import type { HydratedMail } from "./mailHydration";

import {
  useLayoutEffect,
  useState,
  useEffect,
  useMemo,
  useRef,
  useCallback,
} from "react";

import {
  PanelGroup,
  Panel,
  PanelResizeHandle,
} from "react-resizable-panels";

import Sidebar from "./components/Sidebar";
import type { Folder, RemoteFolder } from "./components/Sidebar";

import EmailList from "./components/EmailList";
import type { Email, SearchDocumentSource } from "./components/EmailList";

import EmailView, { type ConversationScope } from "./components/EmailView";
import ContactPanel from "./components/ContactPanel";
import CrmWorkspace, { type CrmState } from "./components/CrmWorkspace";
import { PanelRight } from "lucide-react";

import ConnectModal from "./components/ConnectModal";
import type { ImapConfig } from "./components/ConnectModal";

import SettingsModal from "./components/SettingsModal";
import type { SettingsTab } from "./components/SettingsModal";
import ComposeModal from "./components/ComposeModal";
import { confirmInvoiceSend } from "./components/invoicePreflight";
import type { Draft } from "./components/ComposeModal";
import InlineReply from "./components/InlineReply";
import { addDraftAttachments } from "./components/draftAttachments";
import { textToHtml, sanitizeHtml } from "./components/sanitize";
import type { Label, MailTemplate, SearchFilters, Signature } from "./components/workspaceTypes";
import { EMPTY_SEARCH_FILTERS, activeFilterCount, isUrgentLabel } from "./components/workspaceTypes";
import { useDialogs } from "./components/Dialogs";
import type { MailStatus } from "./components/Sidebar";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const INITIAL_CONFIG: ImapConfig = {
  host: "",
  port: 993,
  login: "",
  password: "",
};

const EMPTY_DRAFT: Draft = {
  to: "",
  cc: "",
  bcc: "",
  subject: "",
  body: "",
  html: "",
  signatureContext: "new",
};
const EMPTY_LABELS: Label[] = [];

type IncomingHeader={has_attachment?:boolean|null;manager_name?:string|null;local_id:number;local_folder:string;revision:number;sync_status?:string;trace_id?:string;origin?:string;outgoing_id?:string;to?:string[];cc?:string[];reply_to?:string[];references?:string;message_id?:string;in_reply_to?:string;preview?:string;sender:string;address:string;subject:string;date:string;unread:boolean;starred:boolean;answered?:boolean;folder:string;uid:number;validity:number};
function fromHeader(h:IncomingHeader,login:string,id:number):Email{
 const location=h.local_folder??h.folder;
 const d=new Date(h.date),valid=!Number.isNaN(d.getTime()),today=new Date(),yesterday=new Date();yesterday.setDate(today.getDate()-1);
 return {id:h.local_id||id,localFolder:location,revision:h.revision,syncStatus:h.sync_status,traceId:h.trace_id,outgoingId:h.outgoing_id,to:h.to,cc:h.cc,replyTo:h.reply_to,references:h.references,messageId:h.message_id,inReplyTo:h.in_reply_to,sender:h.sender,address:h.address,subject:h.subject||"Без темы",date:valid?d.toLocaleString("ru-RU"):h.date,timestamp:valid?d.getTime():undefined,group:valid&&d.toDateString()===today.toDateString()?"Сегодня":valid&&d.toDateString()===yesterday.toDateString()?"Вчера":"Ранее",avatar:h.sender.slice(0,2).toUpperCase(),color:"#4568a8",unread:h.unread,starred:h.starred,answered:h.answered,folder:location.toUpperCase()==="INBOX"?"inbox":`mailbox:${JSON.stringify([login,location])}`,account:login,remote:{folder:h.folder,uid:h.uid,validity:h.validity},preview:h.preview??"",body:"",bodyPending:true,attachment:h.has_attachment??undefined};
}
function mergeHeader(old:Email,h:IncomingHeader,login:string):Email{
 const updated=fromHeader(h,login,h.local_id);
 if(mailCacheKey(old)!==mailCacheKey(updated))return updated;
 return {...old,...updated,attachment:updated.attachment??old.attachment,body:old.body,preview:updated.preview||old.preview,bodyPending:old.bodyPending,attachments:old.attachments,segments:old.segments,html:old.html,attachmentError:old.attachmentError};
}
export default function MailPage() {
  const dialogs = useDialogs();
  const containerRef = useRef<HTMLDivElement>(null);
  const settingWriteQueue = useRef<Promise<void>>(Promise.resolve());
  const saveSettingQueued = useCallback((key: string, payload: string) => {
    const task = settingWriteQueue.current.catch(() => {}).then(() => invoke<void>("save_setting", { key, payload }));
    settingWriteQueue.current = task.catch(() => {});
    return task;
  }, []);

  const [containerWidth, setContainerWidth] = useState(1920);

  const [journalOpen,setJournalOpen]=useState(false);
  const [aiSearchOpen,setAiSearchOpen]=useState(false);
  const [connected, setConnected] = useState(false);
  const [connectOpen, setConnectOpen] = useState(false);
  const [initializing, setInitializing] = useState(true);

  const [config, setConfig] =
    useState<ImapConfig>(INITIAL_CONFIG);

  const [session, setSession] = useState<ImapConfig | null>(null);
  const [accounts,setAccounts] = useState<ImapConfig[]>([]);
  const [savedAccounts,setSavedAccounts] = useState<ImapConfig[]>([]);
  const [syncProgress,setSyncProgress]=useState<{account:string;folder:string;total?:number;completed?:number;status:"ready"|"syncing"|"error"}[]>([]);
  const [outboxOperations,setOutboxOperations]=useState<{operation_id:string;account_key:string;status:string;created_at:number;error?:string|null;subject?:string;recipient?:string;warning_dismissed?:boolean}[]>([]);
  const [moveJobs,setMoveJobs]=useState<{id:number;mailId:number;phase:string;attempts:number}[]>([]);
  const [online,setOnline]=useState(true);
  useEffect(()=>{
    setOnline(typeof navigator==="undefined"?true:navigator.onLine);
    const up=()=>setOnline(true);const down=()=>setOnline(false);
    window.addEventListener("online",up);window.addEventListener("offline",down);
    return()=>{window.removeEventListener("online",up);window.removeEventListener("offline",down);};
  },[]);
  useEffect(()=>{let cancelled=false;let off:(()=>void)|undefined;void listen<{account:string;folder:string;total?:number;completed?:number;status:"ready"|"syncing"|"error"}>("mail-sync-progress",({payload})=>{if(!cancelled)setSyncProgress(old=>{const previous=old.find(x=>x.account===payload.account&&x.folder===payload.folder);return [...old.filter(x=>x.account!==payload.account||x.folder!==payload.folder),{...previous,...payload}];});}).then(fn=>{if(cancelled)fn();else off=fn;}).catch(console.error);return()=>{cancelled=true;off?.();};},[]);
  useEffect(()=>{let active=true;void invoke<{account:string;folder:string;total?:number;completed?:number;status:"ready"|"syncing"|"error"}[]>("cached_sync_progress").then(rows=>{if(active)setSyncProgress(old=>[...old,...rows.filter(r=>!old.some(x=>x.account===r.account&&x.folder===r.folder))]);}).catch(console.error);return()=>{active=false;};},[]);
  const outboxRequest=useRef(0);
  const loadOutbox=useCallback(async()=>{
    const request=++outboxRequest.current;
    try{const rows=await invoke<{operation_id:string;account_key:string;status:string;created_at:number;error?:string|null;subject?:string;recipient?:string;warning_dismissed?:boolean}[]>("list_outgoing_operations");if(request===outboxRequest.current)setOutboxOperations(rows);}catch(error){console.error(error);}
  },[]);
  useEffect(()=>{let disposed=false;let off:(()=>void)|undefined;void listen("outgoing-warning-changed",()=>{if(!disposed)void loadOutbox();}).then(fn=>{if(disposed)fn();else{off=fn;void loadOutbox();}}).catch(console.error);return()=>{disposed=true;off?.();};},[loadOutbox]);
  const loadMoveJobs=useCallback(async()=>{
    try{setMoveJobs(await invoke<{id:number;mailId:number;phase:string;attempts:number}[]>("mail_move_recovery_status"));}catch(error){console.error(error);}
  },[]);
  useEffect(()=>{void loadOutbox();void loadMoveJobs();},[loadOutbox,loadMoveJobs]);
  const [contactOpen,setContactOpen]=useState(false);
  const [contactPinned,setContactPinned]=useState(false);
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"contact-panel-pinned"}).then(v=>{if(active)setContactPinned(v==="true");}).catch(console.error);return()=>{active=false;};},[]);
  const toggleContactPin=useCallback(()=>{const next=!contactPinned;setContactPinned(next);void saveSettingQueued("contact-panel-pinned",String(next)).catch(console.error);},[contactPinned,saveSettingQueued]);
  const [contactWidth,setContactWidth]=useState(380);
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"contact-panel-width"}).then(v=>{const n=Number(v);if(active&&n>=220&&n<=440)setContactWidth(n);}).catch(console.error);return()=>{active=false;};},[]);
  const saveContactWidth=(n:number)=>{setContactWidth(n);void saveSettingQueued("contact-panel-width",String(n)).catch(console.error);};
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"contact-panel-open"}).then(v=>{if(active)setContactOpen(v==="true");}).catch(console.error);return()=>{active=false;};},[]);
  const toggleContact=useCallback((open:boolean)=>{setContactOpen(open);void saveSettingQueued("contact-panel-open",String(open)).catch(console.error);},[saveSettingQueued]);
  const [mailView,setMailView]=useState<"mail"|"dialog">("mail");
  const [theme,setTheme]=useState<"light"|"dark"|"system">("dark");
  useEffect(()=>{
    let active=true;
    void invoke<string|null>("load_setting",{key:"interface-theme"}).then(value=>{if(active&&(value==="light"||value==="dark"||value==="system"))setTheme(value);}).catch(console.error);
    return ()=>{active=false;};
  },[]);
  useEffect(()=>{
    const media=window.matchMedia("(prefers-color-scheme: dark)");
    const apply=()=>{document.documentElement.dataset.theme=theme==="system"?(media.matches?"dark":"light"):theme;};
    apply();media.addEventListener("change",apply);
    return ()=>media.removeEventListener("change",apply);
  },[theme]);
  const [defaultView,setDefaultView]=useState<"mail"|"dialog">("mail");
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"default-mail-view"}).then(value=>{if(active){const mode=value==="dialog"?"dialog":"mail";setDefaultView(mode);setMailView(mode);}}).catch(console.error);return()=>{active=false;};},[]);
  const [settingsOpen,setSettingsOpen] = useState(false);
  const [settingsTab,setSettingsTab]=useState<SettingsTab>("general");
  const openSettings=useCallback((tab:SettingsTab)=>{setSettingsTab(tab);setSettingsOpen(true);},[]);
  const [editing,setEditing] = useState<string|null>(null);
  const [remember,setRemember] = useState(false);
  const [collapsed,setCollapsed] = useState(false);
  const nextId = useRef(0);
  const [panelLayout,setPanelLayout]=useState<number[]|undefined>();
  const [folder, setFolder] = useState<Folder>("inbox");
  const [processingFolders,setProcessingFolders]=useState<{account:string;folder:string}[]>([]);
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"processing-folders"}).then(raw=>{if(active)setProcessingFolders(raw?JSON.parse(raw):[]);}).catch(console.error);return()=>{active=false;};},[]);
  const [remoteFolders, setRemoteFolders] = useState<RemoteFolder[]>([]);
  useEffect(() => {
    let active = true;
    for (const account of accounts) {
      void invoke<RemoteFolder[]>("list_folders", {...account}).then(items => {
        if (active) setRemoteFolders(old => [...old.filter(f => f.account !== account.login), ...items.map(f => ({...f, account: account.login}))]);
      }).catch(console.error);
    }
    return () => { active = false; };
  }, [accounts]);
  const [emails, setEmails] = useState<Email[]>([]);
  const emailsRef=useRef<Email[]>([]);
  useLayoutEffect(()=>{emailsRef.current=emails;},[emails]);
  const accountsRef=useRef<ImapConfig[]>([]);
  useEffect(()=>{accountsRef.current=accounts;},[accounts]);
  const [aiEnabled,setAiEnabled]=useState(false);
  const [aiBusy,setAiBusy]=useState(false);
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"ai-enabled"}).then(v=>{if(active)setAiEnabled(v==="true");}).catch(()=>{});return()=>{active=false;};},[settingsOpen]);
  const hydrationCache=useRef<MailHydrationCache|null>(null);
  if(!hydrationCache.current)hydrationCache.current=new MailHydrationCache(120,8_000_000,2);
  const bodyInFlight=useRef(new Map<string,Promise<void>>());
  const visibleMailIds=useRef<Set<number>>(new Set());
  const invalidateMailHydration=useCallback((id:number)=>{
    hydrationCache.current?.invalidate(id);
    visibleMailIds.current.delete(id);
    for(const key of [...bodyInFlight.current.keys()]){
      if(key.startsWith(`${id}|`))bodyInFlight.current.delete(key);
    }
  },[]);
  const invalidateAllMailHydration=useCallback(()=>{
    hydrationCache.current?.invalidateAll();
    bodyInFlight.current.clear();
  },[]);
  const localSentIds=useRef(new Map<string,number>());
  const sentRequest=useRef(0);
  const latestSent=useRef(new Map<string,number>());
  const refreshLocalSent=useCallback(async(operationId?:string)=>{
    try{
      const request=++sentRequest.current;
      beginSentRefresh(latestSent.current,operationId,request);
      const rows=await invoke<{id:string;login:string;date:number;status:string;messageId:string;inReplyTo:string;references:string;subject:string;recipient:string;body:string;html?:string|null;hasAttachment?:boolean;attachments?:{partPath:string;filename:string;mimeType:string;size?:number}[]}[]>("local_sent_messages",{operationId:operationId??null});
      if(!canApplySentResponse(latestSent.current,operationId,request))return;
      const copies:Email[]=rows.map(row=>{
        let id=localSentIds.current.get(row.id);
        if(id===undefined){id=--nextId.current;localSentIds.current.set(row.id,id);}
        return {id,account:row.login,folder:"local-sent",sender:row.login,address:row.login,to:[row.recipient],subject:row.subject,syncStatus:row.status,outgoingId:row.id,traceId:row.id,date:new Date(row.date*1000).toLocaleString("ru-RU"),timestamp:row.date*1000,group:"Ранее",avatar:row.login.slice(0,2).toUpperCase(),color:"#4568a8",unread:false,starred:false,messageId:row.messageId,inReplyTo:row.inReplyTo,references:row.references,preview:row.body.slice(0,160),body:row.body,html:row.html,bodyPending:false,attachment:row.hasAttachment,attachments:row.attachments?.map(file=>({id:null,filename:file.filename,mime_type:file.mimeType,size:file.size??-1,section:file.partPath,stored:true}))};
      });
      setEmails(old=>mergeSentCopies(old,copies,sentCopyReplacePredicate(latestSent.current,operationId,request)));
    }catch(error){console.error("Local sent copies",error);}
  },[]);
  useEffect(()=>{let disposed=false;let stop:(()=>void)|undefined;void listen<string>("outgoing-operation-changed",({payload})=>{if(!disposed){void refreshLocalSent(payload);void loadOutbox();}}).then(unlisten=>{if(disposed)unlisten();else{stop=unlisten;void refreshLocalSent();void loadOutbox();}}).catch(console.error);void refreshLocalSent();return ()=>{disposed=true;stop?.();};},[refreshLocalSent,loadOutbox]);


  const [selectedId, setSelectedId] =
    useState<number | null>(null);

  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [filters, setFilters] = useState<SearchFilters>({ ...EMPTY_SEARCH_FILTERS, labels: [] });
  const [labels, setLabels] = useState<Label[]>([]);
  const [labelCounts, setLabelCounts] = useState<Record<number, number>>({});
  const [labelCountsLoaded, setLabelCountsLoaded] = useState(false);
  const [recentLabels, setRecentLabels] = useState<number[]>([]);
  const [mailLabels, setMailLabels] = useState<Record<number, Label[]>>({});
  const [mailManagers, setMailManagers] = useState<Record<number, string>>({});
  // Keep the metadata of previously visited folders. Explicit null removes an
  // old assignment, while an omitted field on a live header leaves it alone.
  const rememberMailManagers=useCallback((rows: {mail_id:number;manager_name?:string|null}[])=>{
    setMailManagers(old=>{
      let next=old;
      for(const row of rows){
        if(row.manager_name===undefined)continue;
        const name=row.manager_name||undefined;
        if(next[row.mail_id]===name)continue;
        if(next===old)next={...old};
        if(name)next[row.mail_id]=name;else delete next[row.mail_id];
      }
      return next;
    });
  },[]);
  const [managerColors,setManagerColors]=useState<Record<string,string>>({});
  useEffect(()=>{
    let active=true;
    void invoke<string|null>("load_setting",{key:"crm-manager-avatar-colors"}).then(raw=>{
      if(!active||!raw)return;
      const parsed:unknown=JSON.parse(raw);
      if(parsed&&typeof parsed==="object"&&!Array.isArray(parsed)){
        setManagerColors(Object.fromEntries(Object.entries(parsed).filter(([,v])=>typeof v==="string"&&/^#[0-9a-f]{6}$/i.test(v))));
      }
    }).catch(()=>{});
    return()=>{active=false;};
  },[]);
  const saveManagerColors=useCallback(async(colors:Record<string,string>)=>{
    await saveSettingQueued("crm-manager-avatar-colors",JSON.stringify(colors));
    setManagerColors(colors);
  },[saveSettingQueued]);
  const [activeLabelId, setActiveLabelId] = useState<number | null>(null);
  const [templates, setTemplates] = useState<MailTemplate[]>([]);
  const [searchNotice, setSearchNotice] = useState("");
  const [crmOpen,setCrmOpen]=useState(false);
  const [analyticsOpen,setAnalyticsOpen]=useState(false);
  const [controlOpen,setControlOpen]=useState(false);
  const [initialTaskSeed,setInitialTaskSeed]=useState<TaskSeed|null>(null);
  const [initialTaskStatus,setInitialTaskStatus]=useState<string|undefined>();
  const [workManagerIds,setWorkManagerIds]=useState<number[]>([]);
  const [workScopeReady,setWorkScopeReady]=useState(false);
  useEffect(()=>{
    if(initializing||!connected){setWorkScopeReady(false);return;}
    let active=true;
    const load=async()=>{
      try{
        const raw=await invoke<string|null>("load_setting",{key:WORK_SCOPE_KEY});
        const managers=await invoke<WorkManager[]>("crm_list_managers");
        const ids=initialWorkManagerIds(raw,managers);
        if(!active)return;
        if(raw===null&&ids.length)await saveSettingQueued(WORK_SCOPE_KEY,JSON.stringify(ids));
        if(active){setWorkManagerIds(ids);setWorkScopeReady(true);}
      }catch(error){if(active){setWorkManagerIds([]);setWorkScopeReady(true);console.error("Work scope unavailable",error);}}
    };
    void load();
    return()=>{active=false;};
  },[initializing,connected,saveSettingQueued]);
  const saveWorkManagerIds=useCallback(async(ids:number[])=>{
    const managers=await invoke<WorkManager[]>("crm_list_managers");
    const normalized=activeWorkManagerIds(ids,managers);
    await saveSettingQueued(WORK_SCOPE_KEY,JSON.stringify(normalized));
    setWorkManagerIds(normalized);
    setWorkScopeReady(true);
  },[saveSettingQueued]);
  const [controlCount,setControlCount]=useState<number|null>(null);
  const [controlMarkers,setControlMarkers]=useState<Record<number,MailControlMarker>>({});
  useEffect(()=>{
    setControlCount(null);setControlMarkers({});
    if(initializing||!connected||!workScopeReady)return;
    let active=true,busy=false,dirty=false,forceRefresh=false,scopeRevision=0;
    let timer:number|undefined;
    const refresh=async()=>{
      if(!active)return;
      if(busy){dirty=true;return;}
      busy=true;
      const revision=scopeRevision;
      try{
        const raw=await invoke<string|null>("load_setting",{key:"control-filters"});
        const manager=savedManagerFilter(raw);
        const force=forceRefresh;forceRefresh=false;
        const filter={status:"active",countOnly:true,includeMailMarkers:true,refresh:force,...managerFilter(manager,workManagerIds)};
        const result=await invoke<{count:number;mailMarkers:MailControlMarker[]}>("control_list",{filter});
        if(active&&revision===scopeRevision){setControlCount(result.count);setControlMarkers(indexMailMarkers(result.mailMarkers??[]));window.dispatchEvent(new Event("barabachka-control-snapshot"));}
      }catch(error){if(active){setControlCount(null);setControlMarkers({});console.error("Control count unavailable",error);}}
      finally{busy=false;if(active&&dirty){dirty=false;schedule();}}
    };
    const schedule=()=>{if(!active)return;if(timer!==undefined)window.clearTimeout(timer);timer=window.setTimeout(()=>{timer=undefined;void refresh();},1500);};
    // Count and markers always come from the same authoritative response.
    const acceptCount=()=>{scopeRevision++;setControlCount(null);setControlMarkers({});schedule();};
    window.addEventListener("barabachka-control-changed",acceptCount);
    window.addEventListener("focus",schedule);
    const interval=window.setInterval(()=>{if(document.visibilityState==="visible"){forceRefresh=true;schedule();}},180000);
    const offs:(()=>void)[]=[];
    const invalidate=()=>{scopeRevision++;forceRefresh=true;schedule();};
    for(const event of ["smtp-accepted","crm-client-resolved"]){void listen(event,invalidate).then(fn=>{if(active)offs.push(fn);else fn();}).catch(console.error);}
    schedule();
    return()=>{active=false;offs.forEach(off=>off());if(timer!==undefined)window.clearTimeout(timer);window.clearInterval(interval);window.removeEventListener("barabachka-control-changed",acceptCount);window.removeEventListener("focus",schedule);};
  },[initializing,connected,workManagerIds,workScopeReady]);
  const [taskSummary,setTaskSummary]=useState<{open:number;overdue:number;reminders:number}|null>(null);
  const [taskNotice,setTaskNotice]=useState(0);
  const lastReminderCount=useRef(0);
  useEffect(()=>{
    if(!taskSummary)return;
    const count=taskSummary.reminders;
    if(count>lastReminderCount.current)setTaskNotice(count);
    else if(count===0)setTaskNotice(0);
    else setTaskNotice(old=>Math.min(old,count));
    lastReminderCount.current=count;
  },[taskSummary]);
  useEffect(()=>{
    if(initializing||!connected){setTaskSummary(null);return;}
    let active=true,busy=false,again=false;
    const refresh=async()=>{
      if(!active)return;
      if(busy){again=true;return;}
      busy=true;
      try{const next=await invoke<{open:number;overdue:number;reminders:number}>("tasks_summary");if(active)setTaskSummary(next);}
      catch(error){if(active)console.error("Task summary unavailable",error);}
      finally{busy=false;if(again&&active){again=false;void refresh();}}
    };
    const tick=()=>void refresh();
    tick();const timer=window.setInterval(tick,60000);
    window.addEventListener("barabachka-tasks-changed",tick);
    window.addEventListener("focus",tick);
    return()=>{active=false;window.clearInterval(timer);window.removeEventListener("barabachka-tasks-changed",tick);window.removeEventListener("focus",tick);};
  },[initializing,connected]);
  const [taskNavigationKey,setTaskNavigationKey]=useState(0);
  const taskMailPending=useRef(false);
  const [mailTaskSeed,setMailTaskSeed]=useState<TaskSeed|null>(null);
  const [mailTaskLoading,setMailTaskLoading]=useState(false);
  const [mailTaskNotice,setMailTaskNotice]=useState("");
  useEffect(()=>{if(!mailTaskNotice)return;const timer=window.setTimeout(()=>setMailTaskNotice(""),4500);return()=>window.clearTimeout(timer);},[mailTaskNotice]);
  const [controlFocusCaseKey,setControlFocusCaseKey]=useState<string|null>(null);
  const [controlFocusAttachment,setControlFocusAttachment]=useState<number|null>(null);
  const [returnOrigin,setReturnOrigin]=useState<MailOrigin|null>(null);
  const controlNavigation=useRef<ControlNavigationState|null>(null);
  const analyticsNavigation=useRef<AnalyticsNavigationState|null>(null);
  const [crmState,setCrmState]=useState<CrmState>({tab:"orgs",query:"",orgId:null,contactId:null});
  const openCrm=useCallback((target?:{tab:"orgs"|"contacts";id?:number})=>{
    if(target)setCrmState(old=>({...old,tab:target.tab,orgId:target.tab==="orgs"&&target.id!==undefined?target.id:old.orgId,contactId:target.tab==="contacts"&&target.id!==undefined?target.id:old.contactId,contactFromOrg:null,orgSub:target.tab==="orgs"&&target.id!==undefined&&target.id!==old.orgId?"card":old.orgSub}));
    setAnalyticsOpen(false);
    setControlOpen(false);
    setCrmOpen(true);
  },[]);
  const openAnalytics=useCallback(()=>{setCrmOpen(false);setControlOpen(false);setReadingFocus(false);toggleContact(false);setAnalyticsOpen(true);},[]);
  const openControl=useCallback((caseKey?:string)=>{controlNavigation.current=null;setCrmOpen(false);setAnalyticsOpen(false);setReadingFocus(false);toggleContact(false);setInitialTaskStatus(undefined);setInitialTaskSeed(null);setTaskNavigationKey(v=>v+1);setControlFocusCaseKey(caseKey??null);setControlOpen(true);},[]);
  const openTaskEditor=useCallback((seed:TaskSeed)=>{setMailTaskSeed(seed);},[]);
  const openTaskList=useCallback((status:string)=>{controlNavigation.current=null;setCrmOpen(false);setAnalyticsOpen(false);setReadingFocus(false);toggleContact(false);setControlFocusCaseKey(null);setInitialTaskSeed(null);setInitialTaskStatus(status);setTaskNavigationKey(v=>v+1);setControlOpen(true);},[]);
  const createMailTask=async(email:Email)=>{
    if(taskMailPending.current)return;
    taskMailPending.current=true;setMailTaskLoading(true);setMailTaskNotice("");
    try{
      const seed=await invoke<Omit<TaskSeed,"title">>("tasks_mail_seed",{localId:email.id});
      setMailTaskSeed({...seed,title:("Обработать: "+email.subject).slice(0,300)});
    }catch(cause){window.alert(String(cause));}
    finally{taskMailPending.current=false;setMailTaskLoading(false);}
  };
  const [crmHits,setCrmHits]=useState<{orgs:{id:number;inn:string;name:string|null;city?:string|null;region?:string|null}[];contacts:{id:number;email:string;name:string|null;position?:string|null;organization?:string|null}[]}>({orgs:[],contacts:[]});
  const [searchSources,setSearchSources]=useState<SearchDocumentSource[]>([]);
  const [searchHistory, setSearchHistory] = useState<string[]>([]);
  const searchHistoryRef = useRef<string[]>([]);
  const [freshIds, setFreshIds] = useState<Set<number>>(new Set());
  const freshTimers = useRef(new Map<number, number>());
  const [selectedIds, setSelectedIds] = useState<number[]>([]);
  const [labelsVersion, setLabelsVersion] = useState(0);
  const [folderRefresh, setFolderRefresh] = useState(0);
  const loadLabels = useCallback(async () => {
    try { setLabels(await invoke<Label[]>("list_labels")); } catch { /* cache may not be migrated yet */ }
  }, []);
  const loadLabelCounts = useCallback(async () => {
    try {
      const rows = await invoke<{label_id:number;count:number}[]>("label_mail_counts");
      setLabelCounts(Object.fromEntries(rows.map(row => [row.label_id, row.count])));
      setLabelCountsLoaded(true);
    } catch { /* cache may not be migrated yet */ }
  }, []);
  const loadTemplates = useCallback(async () => {
    try { setTemplates(await invoke<MailTemplate[]>("list_templates")); } catch { /* ignore */ }
  }, []);
  useEffect(() => {
    void loadLabels();
    void loadLabelCounts();
    void loadTemplates();
    let recentActive = true;
    void invoke<string|null>("load_setting", { key: "recent-labels" }).then(raw => {
      if (!recentActive || !raw) return;
      const parsed = JSON.parse(raw) as unknown;
      if (Array.isArray(parsed)) setRecentLabels(parsed.filter((v): v is number => typeof v === "number"));
    }).catch(() => {});
    void invoke<string|null>("load_setting", { key: SEARCH_HISTORY_SETTING_KEY }).then(raw => {
      if (!recentActive) return;
      const history = parseSearchHistory(raw);
      searchHistoryRef.current = history;
      setSearchHistory(history);
    }).catch(() => {});
    let disposed = false;
    const offs: (() => void)[] = [];
    const bind = (event: string, handler: () => void) => {
      void listen(event, () => { if (!disposed) handler(); }).then(off => { if (disposed) off(); else offs.push(off); }).catch(console.error);
    };
    bind("labels-changed", () => { void loadLabels(); void loadLabelCounts(); setLabelsVersion(v => v + 1); });
    bind("folders-changed", () => setFolderRefresh(v => v + 1));
    return () => { disposed = true; recentActive = false; offs.forEach(off => off()); };
  }, [loadLabels, loadLabelCounts, loadTemplates]);
  const saveSearchHistory = useCallback((next: string[]) => {
    searchHistoryRef.current = next;
    setSearchHistory(next);
    void saveSettingQueued(SEARCH_HISTORY_SETTING_KEY, JSON.stringify(next)).catch(console.error);
  }, [saveSettingQueued]);
  const recordSearchHistory = useCallback((query: string) => {
    const clean = query.trim();
    if (!clean) return;
    const current = searchHistoryRef.current;
    const next = addSearchHistory(current, clean);
    if (next.length === current.length && next.every((value, index) => value === current[index])) return;
    saveSearchHistory(next);
  }, [saveSearchHistory]);
  const removeHistoryItem = useCallback((query: string) => {
    saveSearchHistory(removeSearchHistory(searchHistoryRef.current, query));
  }, [saveSearchHistory]);
  const clearSearchHistory = useCallback(() => {
    if (searchHistoryRef.current.length === 0) return;
    saveSearchHistory([]);
  }, [saveSearchHistory]);
  const orderedLabels = useMemo(() => {
    const rank = (id: number) => { const i = recentLabels.indexOf(id); return i < 0 ? Number.MAX_SAFE_INTEGER : i; };
    return [...labels].sort((a, b) => rank(a.id) - rank(b.id));
  }, [labels, recentLabels]);

  const [composeOpen, setComposeOpen] = useState(false);
  const [initialDraft, setInitialDraft] =
    useState<Draft>(EMPTY_DRAFT);

  // Измерение доступной ширины панелей.
  useEffect(() => {
    if (initializing) return;

    const element = containerRef.current;

    if (!element) return;

    const observer = new ResizeObserver(([entry]) => {
      setContainerWidth(
        Math.max(entry.contentRect.width - 2, 1)
      );
    });

    observer.observe(element);
    return () => observer.disconnect();
  }, [initializing]);

  useEffect(()=>{
    let cancelled=false;
    async function restore(){
      try {
        const layout=await invoke<string|null>("load_setting",{key:"panel-layout"});
        if(layout){const sizes=JSON.parse(layout);if(Array.isArray(sizes)&&sizes.length===3&&sizes.every(v=>typeof v==="number"&&Number.isFinite(v)&&v>=0)&&Math.abs(sizes.reduce((a,b)=>a+b,0)-100)<1)setPanelLayout(sizes);}
        const stored=await invoke<string|null>("load_setting",{key:"accounts"});
        const raw=stored??localStorage.getItem("imap_accounts_v1");
        const legacy={host:localStorage.getItem("imap_host")||"",port:Number(localStorage.getItem("imap_port")||993),login:localStorage.getItem("imap_login")||"",password:localStorage.getItem("imap_password")||""};
        const saved:ImapConfig[]=raw?JSON.parse(raw):legacy.host&&legacy.login?[legacy]:[];
        if(!Array.isArray(saved))throw Error("Invalid accounts");
        if(!stored){
          for(const a of saved)if(a.password)await invoke("store_password",{login:a.login,password:a.password});
          await invoke("save_setting",{key:"accounts",payload:JSON.stringify(saved.map(a=>({...a,password:""})))});
          for(const key of ["imap_accounts_v1","imap_host","imap_port","imap_login","imap_password"])localStorage.removeItem(key);
        }
        for(const a of saved)a.password=await invoke<string|null>("load_password",{login:a.login}).catch(()=>null)??"";
        if(cancelled)return;
        setSavedAccounts(saved);
        setSession(saved[0]??null);setConnected(saved.length>0);setFolder("all-inbox");
        const cached=await Promise.all(saved.map(async a=>{
          const {login}=a;
          const folders=await invoke<RemoteFolder[]>("cached_folders",{login}).catch(()=>[]);
          return folders.map(f=>({...f,account:login}));
        }));
        if(cancelled)return;
        setRemoteFolders(cached.flat());
        const drafts=await invoke<{id:string;updated_at:number;account_key:string|null;draft:{to:string[];cc:string[];bcc:string[];subject:string;body:string;html?:string|null;signature_id?:string|null;in_reply_to?:string;references?:string;attachments?:Draft['attachments']};operation_id:string|null}[]>("list_outgoing_drafts");
        if(!cancelled)setEmails(old=>[...old.filter(e=>!e.localDraft),...drafts.filter(d=>!d.operation_id).map((d):Email=>({id:--nextId.current,localDraft:{id:d.id,accountKey:d.account_key??undefined,to:d.draft.to.join(", "),cc:d.draft.cc.join(", "),bcc:d.draft.bcc.join(", "),subject:d.draft.subject,body:d.draft.body,html:d.draft.html??undefined,signatureId:d.draft.signature_id===null||d.draft.signature_id===undefined?undefined:d.draft.signature_id,inReplyTo:d.draft.in_reply_to,references:d.draft.references,attachments:d.draft.attachments},timestamp:d.updated_at*1000,sender:d.draft.to.join(", ")||"Без получателя",address:d.draft.to.join(", "),subject:d.draft.subject||"Без темы",preview:d.draft.body.slice(0,160),body:d.draft.body,date:new Date(d.updated_at*1000).toLocaleString("ru-RU"),group:"Ранее",avatar:"Ч",color:"#57677e",unread:false,starred:false,folder:"drafts"}))]);
        setInitializing(false);
        // Start retrying listeners even if the network is down at launch.
        setAccounts(saved.filter(a=>a.password));
        if(!saved.length)setSettingsOpen(true);
      }catch{if(!cancelled)setSettingsOpen(true);}
      finally{if(!cancelled)setInitializing(false);}
    }
    void restore();return()=>{cancelled=true;};
  },[]);
  async function persistAccounts(next:ImapConfig[]){
    await invoke("save_setting",{key:"accounts",payload:JSON.stringify(next.map(a=>({...a,password:""})))});
    setSavedAccounts(next);
  }
  function editAccount(a?:ImapConfig){
    setEditing(a?.login??null);
    setRemember(Boolean(a?.password));
    setConfig(a?{...a,password:accounts.find(x=>x.login===a.login)?.password||a.password}:INITIAL_CONFIG);
    setConnectOpen(true);
  }
  async function removeAccount(login:string){
    await invoke("forget_password",{login});
    await persistAccounts(savedAccounts.filter(a=>a.login!==login));
    const live=accounts.filter(a=>a.login!==login);
    const remaining=savedAccounts.filter(a=>a.login!==login);
    setAccounts(live);setSession(live[0]??remaining[0]??null);setConnected(remaining.length>0);
    setEmails(old=>old.filter(e=>e.account!==login));setRemoteFolders(old=>old.filter(f=>f.account!==login));
    setFolder("all-inbox");setSelectedId(null);
  }

  const syncJobs=useRef(new Map<string,{token:string;config:ImapConfig;folder:Folder}>());
  const [syncListenerReady,setSyncListenerReady]=useState(false);
  const revisions=useRef(new Map<number,number>());
  const clearFreshOne = useCallback((id:number)=>{
    const timer=freshTimers.current.get(id);
    if(timer!==undefined){window.clearTimeout(timer);freshTimers.current.delete(id);}
    setFreshIds(old=>{if(!old.has(id))return old;const next=new Set(old);next.delete(id);return next;});
  },[]);
  const clearAllFresh = useCallback(()=>{
    for(const timer of freshTimers.current.values())window.clearTimeout(timer);
    freshTimers.current.clear();
    setFreshIds(old=>old.size?new Set():old);
  },[]);
  const markFresh = useCallback((id:number)=>{
    setFreshIds(old=>old.has(id)?old:new Set([...old,id]));
    const existing=freshTimers.current.get(id);
    if(existing!==undefined)window.clearTimeout(existing);
    freshTimers.current.set(id,window.setTimeout(()=>clearFreshOne(id),1800));
  },[]);
  useEffect(()=>()=>{for(const timer of freshTimers.current.values())window.clearTimeout(timer);freshTimers.current.clear();},[]);
  const receive=useRef<(header:IncomingHeader & {account:string})=>void>(()=>{});
  useEffect(()=>{
    let cancelled=false;
    const unlisten=listen<IncomingHeader & {account:string}>("new-email",({payload})=>{if(!cancelled)receive.current(payload);});
    void unlisten.then(()=>{if(!cancelled)setSyncListenerReady(true);}).catch(console.error);
    return ()=>{
      cancelled=true;
      void unlisten.then(off=>off()).catch(console.error);
      for(const job of syncJobs.current.values())void invoke("stop_listening",{token:job.token}).catch(console.error);
      syncJobs.current.clear();
    };
  },[]);
  useEffect(()=>{
    if(!syncListenerReady)return;
    const desired=new Map<string,{config:ImapConfig;name:string;folder:Folder}>();
    if(connected)for(const config of accounts){
      const names=new Set(["INBOX",...remoteFolders.filter(f=>f.account===config.login&&!f.attributes.some(a=>a.toLowerCase().includes("noselect"))&&f.name.toUpperCase()!=="INBOX").map(f=>f.name)]);
      for(const name of names)desired.set(JSON.stringify([config.host,config.port,config.login,name]),{config,name,folder:name==="INBOX"?"inbox":`mailbox:${JSON.stringify([config.login,name])}`});
    }
    for(const [key,job] of syncJobs.current){
      if(desired.get(key)?.config.password===job.config.password)continue;
      syncJobs.current.delete(key);
      void invoke("stop_listening",{token:job.token}).catch(console.error);
    }
    for(const [key,job] of desired){
      if(syncJobs.current.has(key))continue;
      const token=crypto.randomUUID();
      syncJobs.current.set(key,{token,config:job.config,folder:job.folder});
      void invoke("start_listening",{...job.config,since:"01-Jan-1970",token,folder:job.name}).then(()=>{
        if(syncJobs.current.get(key)?.token!==token)return invoke("stop_listening",{token});
      }).catch(error=>{
        if(syncJobs.current.get(key)?.token===token)syncJobs.current.delete(key);
        console.error(error);
      });
    }
  },[syncListenerReady,connected,accounts,remoteFolders]);

  // Поиск с debounce 200 мс.
  useEffect(() => {
    const timeout = window.setTimeout(() => {
      setDebouncedSearch(search);
    }, 200);
    return () => window.clearTimeout(timeout);
  }, [search]);

  // react-resizable-panels v2 использует проценты.
  // Переводим минимальные размеры из px в проценты.
  const sidebarMinSize = Math.min(30,(180 / containerWidth) * 100);
  const sidebarMaxSize = Math.max(sidebarMinSize,Math.min(30,360 / containerWidth * 100));
  const sidebarDefaultSize = Math.max(sidebarMinSize,Math.min(sidebarMaxSize,panelLayout?.[0] ?? 240 / containerWidth * 100));
  const listMinSize = (250 / containerWidth) * 100;
  const viewMinSize = (300 / containerWidth) * 100;
  const [readingFocus,setReadingFocus]=useState(false);
  const contactFocus=selectedId!==null && contactOpen && (!contactPinned && containerWidth < 1500 || containerWidth < 1100);
  const workspaceFocus=contactFocus||(selectedId!==null&&readingFocus);
  const contactTargetWidth=Math.min(contactWidth,Math.floor((containerWidth-64)*0.55));
  const {groupRef,onLayout:handleWorkspaceLayout,applyLayout}=useWorkspace(containerWidth,workspaceFocus,connected&&!initializing,sizes=>{void saveSettingQueued("panel-layout",JSON.stringify(sizes)).catch(console.error);},panelLayout,crmOpen||analyticsOpen||controlOpen);
  const applyWorkspaceSettings=useCallback(async(next:{width:number;pinned:boolean})=>{
    setContactWidth(next.width);setContactPinned(next.pinned);
    let ok=true;
    try{await saveSettingQueued("contact-panel-width",String(next.width));}catch(e){console.error(e);ok=false;}
    try{await saveSettingQueued("contact-panel-pinned",String(next.pinned));}catch(e){console.error(e);ok=false;}
    return ok;
  },[saveSettingQueued]);
  const resetPanelLayout=useCallback(async()=>{
    const sizes=[13,29,58];
    setReadingFocus(false);
    setPanelLayout(sizes);
    applyLayout(sizes);
    try{await saveSettingQueued("panel-layout",JSON.stringify(sizes));return true;}catch(e){console.error(e);return false;}
  },[applyLayout,saveSettingQueued]);

  type PageEntry={login:string;header:IncomingHeader};
  type PageCursor=FolderCursor|InboxCursor;
  const pageTarget=useMemo(()=>{
    if(folder==="all-inbox")return {kind:"all" as const};
    let login:string|undefined,name="INBOX";
    if(folder.startsWith("account:"))login=folder.slice(8);
    else if(folder.startsWith("mailbox:")){[login,name]=JSON.parse(folder.slice(8)) as [string,string];}
    else if(folder==="inbox")login=session?.login;
    const owner=savedAccounts.find(a=>a.login===login);
    return owner?{kind:"folder" as const,owner,name}:null;
  },[folder,session?.login,savedAccounts]);
  // One extra live connection for the selected non-INBOX mailbox.
  const priorityKey=pageTarget?.kind==="folder"&&pageTarget.name.toUpperCase()!=="INBOX"
    ?JSON.stringify([pageTarget.owner.host,pageTarget.owner.port,pageTarget.owner.login,pageTarget.name]):"";
  useEffect(()=>{
    const job=priorityKey&&connected&&syncListenerReady?syncJobs.current.get(priorityKey):undefined;
    if(!job){void invoke("clear_priority_mail_folder").catch(console.error);return;}
    const name=(JSON.parse(priorityKey) as [string,number,string,string])[3];
    void invoke("prioritize_mail_folder",{...job.config,folder:name,token:job.token}).catch(console.error);
    return ()=>{void invoke("clear_priority_mail_folder").catch(console.error);};
  },[priorityKey,connected,syncListenerReady,accounts,remoteFolders]);
  const urgentLabel=useMemo(()=>labels.find(isUrgentLabel)??null,[labels]);
  const urgentCount=urgentLabel?(labelCounts[urgentLabel.id]??0):0;
  const urgentMode=folder==="urgent"&&!!urgentLabel;
  const effectiveFilters=useMemo(()=>urgentMode&&urgentLabel?{...EMPTY_SEARCH_FILTERS,labels:[urgentLabel.id]}:filters,[urgentMode,urgentLabel,filters]);
  const filtersActive=activeFilterCount(effectiveFilters)>0||!!debouncedSearch.trim()||!!(effectiveFilters.query??"").trim();
  const searchQuery=debouncedSearch.trim()||(effectiveFilters.query??"").trim();
  const pageEnabled=filtersActive||!!pageTarget&&!search.trim();
  const crmSearchKey=JSON.stringify([searchQuery,effectiveFilters,folder,savedAccounts.map(a=>[a.host,a.port,a.login]),session?.login]);
  const crmSearchKeyRef=useRef(crmSearchKey);
  crmSearchKeyRef.current=crmSearchKey;
  useEffect(()=>{setCrmHits({orgs:[],contacts:[]});setSearchSources([]);},[crmSearchKey]);
  const pageKey=JSON.stringify([pageEnabled,searchQuery,effectiveFilters,folder,savedAccounts.map(a=>[a.host,a.port,a.login]),session?.login,folderRefresh]);
  const pageKeyRef=useRef(pageKey);
  pageKeyRef.current=pageKey;
  const pages=useMailPages<PageEntry,PageCursor>(pageKey,async cursor=>{
    const requestKey=crmSearchKey;
    const rememberHeaders=(headers:IncomingHeader[])=>{
      if(pageKeyRef.current===pageKey)rememberMailManagers(headers.map(h=>({mail_id:h.local_id,manager_name:h.manager_name})));
    };
    if(filtersActive){
      const result=await invoke<import("./mailPages").Page<PageEntry,InboxCursor> & {unindexed_bodies?:number;crm_organizations?:{id:number;inn:string;name:string|null;city?:string|null;region?:string|null}[];crm_contacts?:{id:number;email:string;name:string|null;position?:string|null;organization?:string|null}[];sources?:SearchDocumentSource[]}>("search_cache_page",{accounts:savedAccounts.map(({host,port,login})=>({host,port,login})),query:searchQuery,filters:effectiveFilters,cursor,limit:100});
      if(crmSearchKeyRef.current===requestKey){
        if(!cursor){setCrmHits({orgs:result.crm_organizations??[],contacts:result.crm_contacts??[]});setSearchSources(result.sources??[]);}
        else {
          if(result.crm_organizations?.length||result.crm_contacts?.length)setCrmHits(old=>({orgs:[...old.orgs,...(result.crm_organizations??[])],contacts:[...old.contacts,...(result.crm_contacts??[])]}));
          if(result.sources?.length)setSearchSources(old=>[...old,...(result.sources??[]).filter(source=>!old.some(item=>item.accountKey===source.accountKey&&item.folder===source.folder&&item.validity===source.validity&&item.uid===source.uid&&item.attachmentId===source.attachmentId&&item.extractionId===source.extractionId&&item.kind===source.kind&&JSON.stringify(item.locator)===JSON.stringify(source.locator)))]);
        }
      }
      const missing=result.unindexed_bodies??0;
      if(crmSearchKeyRef.current===requestKey)setSearchNotice(missing>0?`Тексты писем ещё не загружены локально (${missing} шт.): поиск по содержимому и вложениям может быть неполным.`:"");
      rememberHeaders(result.items.map(item=>item.header));
      return {items:result.items,next_cursor:result.next_cursor};
    }
    if(crmSearchKeyRef.current===requestKey){
      setSearchNotice("");
      setCrmHits({orgs:[],contacts:[]});
    }
    if(!pageEnabled||!pageTarget||!savedAccounts.length)return {items:[],next_cursor:null};
    if(pageTarget.kind==="all"){
      const result=await fetchInboxPage<IncomingHeader>(savedAccounts,cursor as InboxCursor|null);
      rememberHeaders(result.items.map(item=>item.header));
      return result;
    }
    const result=await fetchFolderPage<IncomingHeader>(pageTarget.owner,pageTarget.name,cursor as FolderCursor|null);
    rememberHeaders(result.items);
    return {items:result.items.map(header=>({login:pageTarget.owner.login,header})),next_cursor:result.next_cursor};
  },item=>String(item.header.local_id));
  const patch=pages.patch;
  useEffect(()=>{
    const q=debouncedSearch.trim();
    if(!q||q!==search.trim()||pages.loading)return;
    const timer=window.setTimeout(()=>recordSearchHistory(q),600);
    return ()=>window.clearTimeout(timer);
  },[debouncedSearch,search,pages.loading,recordSearchHistory]);
  useEffect(()=>{clearAllFresh();},[folder,search,debouncedSearch,filters,clearAllFresh]);
  useEffect(()=>{
    if(folder!=="urgent"||!urgentLabel||!labelCountsLoaded)return;
    if((labelCounts[urgentLabel.id]??0)===0)setFolder("all-inbox");
  },[folder,urgentLabel,labelCounts,labelCountsLoaded]);
  useLayoutEffect(()=>{
    receive.current=payload=>{
      const owner=savedAccounts.find(a=>JSON.stringify([a.host,a.port,a.login])===payload.account);
      if(!owner)return;
      const previousRevision=revisions.current.get(payload.local_id)??0;
      if(previousRevision>=payload.revision)return;
      if(revisions.current.size>=20000){
        const oldest=revisions.current.keys().next().value;
        if(oldest!==undefined)revisions.current.delete(oldest);
      }
      revisions.current.set(payload.local_id,payload.revision);
      // A revision is usually a read/star/preview change, not new content.
      const previousMail=emailsRef.current.find(e=>e.id===payload.local_id);
      if(previousMail&&mailCacheKey(previousMail)!==mailCacheKey(fromHeader(payload,owner.login,payload.local_id)))invalidateMailHydration(payload.local_id);
      const name=payload.local_folder;
      const include=filtersActive?null:pageTarget?.kind==="all"?name.toUpperCase()==="INBOX":
        pageTarget?.owner.login===owner.login&&pageTarget?.name===name;
      const freshArrival=isFreshArrival({origin:payload.origin,local_id:payload.local_id,revision:payload.revision},{previousRevision,visible:include===true});
      const row={login:owner.login,header:payload};
      if(payload.outgoing_id){
        const previous=localSentIds.current.get(payload.outgoing_id);
        // Keep the selected local copy until the linked header is actually available.
        if(previous!==undefined && include!==true){
          setEmails(old=>{
            const copy=old.find(e=>e.id===previous && e.outgoingId===payload.outgoing_id);
            if(!copy)return old;
            const linked=handoffLocalSentCopy(fromHeader(payload,owner.login,payload.local_id),copy);
            return [...old.filter(e=>e.id!==previous&&e.id!==linked.id),linked];
          });
          setSelectedId(id=>handoffSelectedId(id,previous,payload.local_id));
        }
      }
      patch(rows=>patchRow(rows,row,x=>String(x.header.local_id),x=>x.header.revision,include));
      if(freshArrival)markFresh(payload.local_id);
      if(payload.trace_id?.startsWith("move-"))void loadMoveJobs();
      // Selected and thread rows can outlive their membership in this page.
      if(!include)setEmails(old=>{
        const i=old.findIndex(e=>e.id===payload.local_id);
        if(i<0||(old[i].revision??0)>=payload.revision)return old;
        const next=old.slice();
        next[i]=mergeHeader(old[i],payload,owner.login);
        return next;
      });
    };
  },[patch,pageTarget,searchQuery,savedAccounts,markFresh,loadMoveJobs,invalidateMailHydration]);

  useEffect(()=>{
    const subscriptions=[
      listen<number>("mail-retired",({payload})=>{
        revisions.current.set(payload,Infinity);
        rememberMailManagers([{mail_id:payload,manager_name:null}]);
        invalidateMailHydration(payload);
        patch(rows=>rows.filter(r=>r.header.local_id!==payload));
        setEmails(old=>old.filter(e=>e.id!==payload));
        void loadMoveJobs();
      }),
      listen<{account:string;folder:string;validity:number}>("imap-cache-reset",({payload})=>{
        const login=savedAccounts.find(a=>JSON.stringify([a.host,a.port,a.login])===payload.account)?.login;
        invalidateAllMailHydration();
        patch(rows=>rows.filter(({login:l,header:h})=>l!==login||h.folder!==payload.folder||h.validity===payload.validity||!!h.sync_status));
      }),
      listen<{account:string;folder:string;validity:number;changes:{uid:number;present:boolean}[]}>("mail-locations-changed",({payload})=>{
        const login=savedAccounts.find(a=>JSON.stringify([a.host,a.port,a.login])===payload.account)?.login;
        const removed=new Set(payload.changes.filter(x=>!x.present).map(x=>x.uid));
        const touched=removed;
        for(const item of emailsRef.current){
          if(item.account===login&&item.remote&&item.remote.folder===payload.folder&&item.remote.validity===payload.validity&&touched.has(item.remote.uid))invalidateMailHydration(item.id);
        }
        patch(rows=>rows.filter(({login:l,header:h})=>l!==login||h.folder!==payload.folder||h.validity!==payload.validity||h.sync_status||!removed.has(h.uid)));
      })
    ];
    return()=>subscriptions.forEach(p=>void p.then(off=>off()).catch(console.error));
  },[savedAccounts,patch,loadMoveJobs,invalidateMailHydration,invalidateAllMailHydration,rememberMailManagers]);

  useLayoutEffect(()=>{
    if(!pages.items.length)return;
    for(const {header:h} of pages.items){
      if((revisions.current.get(h.local_id)??0)<h.revision)revisions.current.set(h.local_id,h.revision);
    }
    for(const {header:h} of pages.items){
      if(!h.outgoing_id)continue;
      const previous=localSentIds.current.get(h.outgoing_id);
      if(previous!==undefined)setSelectedId(id=>handoffSelectedId(id,previous,h.local_id));
    }
    setEmails(old=>{
      const pending=new Map(pages.items.map(r=>[r.header.local_id,r]));
      const linked=new Set(pages.items.map(r=>r.header.outgoing_id).filter(Boolean));
      let changed=false;
      const next:Email[]=[];
      for(const e of old){
        if(!e.remote&&e.outgoingId&&linked.has(e.outgoingId)){changed=true;continue;}
        const row=pending.get(e.id);
        pending.delete(e.id);
        if(row&&row.header.revision>(e.revision??0)){
          changed=true;
          next.push(mergeHeader(e,row.header,row.login));
        }else next.push(e);
      }
      for(const {header,login} of pending.values()){
        const linked=fromHeader(header,login,header.local_id);
        const copy=header.outgoing_id?old.find(e=>!e.remote&&e.outgoingId===header.outgoing_id):undefined;
        next.push(handoffLocalSentCopy(linked,copy));
      }
      return changed||pending.size?next:old;
    });
  },[pages.items]);
  const pageLocations=useMemo(()=>new Set(pages.items.map(r=>r.header.local_id)),[pages.items]);
  const filteredEmails = useMemo(() => {
    const timestamp=(e:Email)=>e.timestamp ?? (!e.remote && e.id>0 ? e.id : 0);
    if(filtersActive){
      return emails.filter(e=>pageLocations.has(e.id)).sort((a,b)=>timestamp(b)-timestamp(a)||(b.remote?.uid??0)-(a.remote?.uid??0));
    }
    const query = debouncedSearch.trim().toLowerCase();
    const mailbox=folder.startsWith("mailbox:")?JSON.parse(folder.slice(8)) as [string,string]:null;
    return emails
      .filter(email=>!email.remote||!pageEnabled||pageLocations.has(email.id)||email.id===selectedId)
      .filter((email) => !!query || (folder === "all-inbox" ? email.folder === "inbox" : folder.startsWith("account:") ? email.folder === "inbox" && email.account === folder.slice(8) : mailbox ? (()=>{const [login,name]=mailbox;return email.account===login && (name.toUpperCase()==="INBOX"?email.folder==="inbox":(email.localFolder===name||(email.folder==="local-sent"&&(/^(sent|sent items|sent messages|inbox[./]sent)$/i.test(name)||remoteFolders.some(f=>f.account===login&&f.name===name&&f.attributes.some(a=>/sent/i.test(a)))))));})() : (email.folder === folder || (folder==="sent"&&(email.folder==="local-sent"||!!email.outgoingId||remoteFolders.some(f=>f.account===email.account&&f.name===email.localFolder&&(f.attributes.some(a=>/sent/i.test(a))||/^(sent|sent items|sent messages|inbox[./]sent)$/i.test(f.name)))))) && (folder !== "inbox" || email.account === session?.login)))
      .filter((email) => {
        if (!query) return true;
        if(email.remote)return pageLocations.has(email.id);

        return [
          email.sender,
          email.address,
          email.subject,
          ...(email.remote ? [] : [email.preview,email.body]),
          email.date,
        ].some((value) =>
          value.toLowerCase().includes(query)
        );
      })
      .sort((a, b) => timestamp(b)-timestamp(a) || (b.remote?.uid ?? 0)-(a.remote?.uid ?? 0));
  }, [emails, folder, debouncedSearch, session, pageLocations, remoteFolders, filtersActive,pageEnabled,selectedId]);

  const visibleEmails=filteredEmails;
  const activeLabel = useMemo(()=>labels.find(l=>l.id===activeLabelId) ?? null,[labels,activeLabelId]);
  const labelIdsSig = useMemo(()=>[...new Set([...visibleEmails.filter(e=>e.id>0).map(e=>e.id),...(selectedId&&selectedId>0?[selectedId]:[])])].join(","),[visibleEmails,selectedId]);
  useEffect(()=>{
    if(!labelIdsSig){setMailLabels(old=>Object.keys(old).length?{}:old);return;}
    let active=true;
    let loading=false;
    let dirty=false;
    const ids=labelIdsSig.split(",").map(Number);
    const refresh=async()=>{
      if(!active)return;
      if(loading){dirty=true;return;}
      loading=true;
      try{
        const rows: {mail_id:number;labels:Label[];manager_name?:string|null}[]=[];
        for(let i=0;i<ids.length&&active;i+=1000){
          rows.push(...await invoke<typeof rows>("labels_for_mails",{mailIds:ids.slice(i,i+1000)}));
        }
        if(active){
          const nextLabels=Object.fromEntries(rows.filter(r=>r.labels.length).map(r=>[r.mail_id,r.labels]));
          const names=new Map(rows.map(r=>[r.mail_id,r.manager_name??null]));
          setMailLabels(old=>JSON.stringify(old)===JSON.stringify(nextLabels)?old:nextLabels);
          rememberMailManagers(ids.map(mail_id=>({mail_id,manager_name:names.get(mail_id)??null})));
        }
      }catch{/* preserve existing metadata on transient errors */}
      finally{loading=false;if(active&&dirty){dirty=false;scheduler.schedule();}}
    };
    const scheduler=createRefreshScheduler(()=>void refresh(),250);
    const onFocus=()=>scheduler.schedule();
    void refresh();
    const timer=window.setInterval(()=>{if(document.visibilityState==="visible")scheduler.schedule();},30000);
    window.addEventListener("focus",onFocus);
    let unlisten:(()=>void)|undefined;
    void listen("crm-client-resolved",()=>scheduler.schedule()).then(off=>{if(active)unlisten=off;else off();}).catch(console.error);
    return ()=>{active=false;scheduler.cancel();unlisten?.();window.clearInterval(timer);window.removeEventListener("focus",onFocus);};
  },[labelIdsSig, labelsVersion, crmOpen, rememberMailManagers]);
  const selectedEmail =
    emails.find((email) => email.id === selectedId) ?? null;

  type ConversationChoice={seed:number;scope:ConversationScope;address?:string};
  type ConversationCard={address:string;contact:{id:number;name:string|null}|null;organizations:{id:number;name:string|null;shortName?:string|null}[];suspectOrganizations?:unknown[];quarantinedOrganizations?:unknown[]};
  const [conversationChoice,setConversationChoice]=useState<ConversationChoice|null>(null);
  const choice=conversationChoice?.seed===selectedId?conversationChoice:null;
  const conversationScope=mailView==="dialog"?(choice?.scope??"dialog"):"dialog";
  const conversationAccounts=useMemo(()=>savedAccounts.map(({host,port,login})=>({host,port,login})),[savedAccounts]);
  const conversationOwn=useMemo(()=>new Set(savedAccounts.map(a=>a.login.trim().toLowerCase())),[savedAccounts]);
  const cleanAddress=(raw:string|undefined)=>{const s=(raw??"").trim();const value=(s.match(/<([^<>]+)>\s*$/)?.[1]??s).trim().toLowerCase();return /^[^\s<>,;@]+@[^\s<>,;@]+$/.test(value)?value:"";};
  const senderAddress=cleanAddress(selectedEmail?.address);
  const recipients=[...new Set((selectedEmail?.to??[]).map(cleanAddress).filter(a=>a&&!conversationOwn.has(a)))];
  const conversationAddress=choice?.address||(senderAddress&&!conversationOwn.has(senderAddress)?senderAddress:recipients.length===1?recipients[0]:"");
  const conversationKey=JSON.stringify([selectedId,conversationScope,conversationAddress]);
  const [conversationLookup,setConversationLookup]=useState<{key:string;card?:ConversationCard;error?:string}|null>(null);
  const lookup=conversationLookup?.key===conversationKey?conversationLookup:null;
  useEffect(()=>{
    if(mailView!=="dialog"||conversationScope==="dialog"||!conversationAddress)return;
    let active=true;
    void invoke<ConversationCard>("crm_contact_card",{address:conversationAddress}).then(card=>{if(active)setConversationLookup({key:conversationKey,card});}).catch(error=>{if(active)setConversationLookup({key:conversationKey,error:String(error)});});
    return()=>{active=false;};
  },[mailView,conversationKey,conversationScope,conversationAddress]);
  const conversationCard=lookup?.card;
  const conversationOrg=conversationCard?.organizations.length===1&&!conversationCard.suspectOrganizations?.length&&!conversationCard.quarantinedOrganizations?.length?conversationCard.organizations[0]:null;
  const conversationError=conversationScope==="dialog"?"":!conversationAddress?"Выберите участника в карточке клиента и нажмите «Переписка».":lookup?.error??(conversationScope==="organization"&&conversationCard&&!conversationOrg?"Организация не определена однозначно. Проверьте связи клиента.":"");
  const historyReady=mailView==="dialog"&&conversationScope!=="dialog"&&!!conversationCard&&!conversationError;
  type ConversationEntry={login:string;header:IncomingHeader};
  const historyPages=useMailPages<ConversationEntry,InboxCursor>(JSON.stringify([historyReady,conversationKey,conversationCard?.contact?.id,conversationOrg?.id,conversationAccounts]),cursor=>{
    if(!historyReady)return Promise.resolve({items:[],next_cursor:null});
    const args={accounts:conversationAccounts,cursor,limit:40};
    if(conversationScope==="organization"&&conversationOrg)return invoke<Page<ConversationEntry,InboxCursor>>("crm_organization_history_page",{...args,organizationId:conversationOrg.id});
    if(conversationCard?.contact)return invoke<Page<ConversationEntry,InboxCursor>>("crm_contact_history_page",{...args,contactId:conversationCard.contact.id});
    return invoke<Page<ConversationEntry,InboxCursor>>("contact_history_page",{...args,address:conversationAddress});
  },entry=>JSON.stringify([entry.login,entry.header.folder,entry.header.validity,entry.header.uid]));
  const historyLocations=useMemo(()=>new Set(historyReady?historyPages.items.map(({login,header})=>JSON.stringify([login,header.folder,header.validity,header.uid])):[]),[historyReady,historyPages.items]);
  useEffect(()=>{
    if(!historyReady||!historyPages.items.length)return;
    const incoming=historyPages.items.map(({login,header})=>fromHeader(header,login,--nextId.current));
    setEmails(old=>{
      const locations=new Set(old.filter(e=>e.remote).map(e=>JSON.stringify([e.account,e.remote!.folder,e.remote!.validity,e.remote!.uid])));
      const ids=new Set(old.map(e=>e.id));
      const added=incoming.filter(e=>{const key=JSON.stringify([e.account,e.remote!.folder,e.remote!.validity,e.remote!.uid]);if(locations.has(key)||ids.has(e.id))return false;locations.add(key);ids.add(e.id);return true;});
      return added.length?[...old,...added]:old;
    });
  },[historyReady,historyPages.items]);
  const historyEmails=useMemo(()=>historyReady?emails.filter(e=>e.remote&&historyLocations.has(JSON.stringify([e.account,e.remote.folder,e.remote.validity,e.remote.uid]))):[],[historyReady,historyLocations,emails]);
  const openConversation=useCallback((scope:ConversationScope,address?:string)=>{
    if(selectedId==null)return;
    setConversationChoice({seed:selectedId,scope,address});
    setMailView("dialog");
  },[selectedId]);
  const changeConversationScope=(scope:ConversationScope)=>openConversation(scope,choice?.address);
  const [threadResult,setThreadResult]=useState<{seed:number;keys:Set<string>}|null>(null);
  const threadFolder=selectedEmail?.remote?.folder;
  const threadUid=selectedEmail?.remote?.uid;
  const threadValidity=selectedEmail?.remote?.validity;
  const threadAccount=selectedEmail?.account;
  useEffect(()=>{
    setThreadResult(null);
    if(mailView!=="dialog"||conversationScope!=="dialog"||selectedId==null||threadFolder===undefined||threadUid===undefined||threadValidity===undefined)return;
    const owner=savedAccounts.find(a=>a.login===threadAccount);
    if(!owner)return;
    let cancelled=false;
    let refreshing=false;
    const refresh=()=>{
      if(cancelled||refreshing)return;
      refreshing=true;
      void invoke<IncomingHeader[]>("cached_mail_thread",{host:owner.host,port:owner.port,login:owner.login,folder:threadFolder,uid:threadUid,validity:threadValidity}).then(headers=>{
      if(cancelled)return;
      const keys=new Set(headers.map(h=>JSON.stringify([h.folder,h.validity,h.uid])));
      const candidates=headers.map(h=>fromHeader(h,owner.login,--nextId.current));
      setEmails(previous=>{
        const locations=new Set(previous.filter(e=>e.account===owner.login&&e.remote).map(e=>JSON.stringify([e.remote!.folder,e.remote!.validity,e.remote!.uid])));
        const knownIds=new Set(previous.map(e=>e.id));
        const missing=candidates.filter(e=>{if(knownIds.has(e.id))return false;const key=JSON.stringify([e.remote!.folder,e.remote!.validity,e.remote!.uid]);if(locations.has(key))return false;locations.add(key);return true;});
        const previews=new Map(headers.map(h=>[JSON.stringify([h.folder,h.validity,h.uid]),h.preview??""]));
        let changed=missing.length>0;
        const updated=previous.map(e=>{
          if(e.account!==owner.login||!e.remote)return e;
          const preview=previews.get(JSON.stringify([e.remote.folder,e.remote.validity,e.remote.uid]));
          if(preview===undefined||preview===e.preview)return e;
          changed=true;
          return {...e,preview};
        });
        return changed?[...updated,...missing]:previous;
      });
      setThreadResult(old=>old?.seed===selectedId&&old.keys.size===keys.size&&[...keys].every(key=>old.keys.has(key))?old:{seed:selectedId,keys});
    }).catch(()=>{}).finally(()=>{refreshing=false;});
    };
    const scheduler=createRefreshScheduler(refresh,120);
    refresh();
    let disposed=false;
    const unlisteners:(()=>void)[]=[];
    for(const event of ["new-email","mail-retired","mail-locations-changed","imap-cache-reset","smtp-accepted","outgoing-operation-changed"]){
      void listen(event,()=>scheduler.schedule()).then(off=>{if(disposed)off();else unlisteners.push(off);}).catch(console.error);
    }
    const reconcile=()=>{if(document.visibilityState==="visible")scheduler.schedule();};
    const onVisibility=()=>reconcile();
    const onOnline=()=>scheduler.schedule();
    const onFocus=()=>reconcile();
    document.addEventListener("visibilitychange",onVisibility);
    window.addEventListener("online",onOnline);
    window.addEventListener("focus",onFocus);
    // Rare safety reconciliation for events missed while the app was suspended.
    const timer=window.setInterval(onVisibility,300000);
    return ()=>{cancelled=true;disposed=true;scheduler.cancel();window.clearInterval(timer);document.removeEventListener("visibilitychange",onVisibility);window.removeEventListener("online",onOnline);window.removeEventListener("focus",onFocus);unlisteners.forEach(off=>off());};
  },[mailView,conversationScope,selectedId,threadFolder,threadUid,threadValidity,threadAccount,savedAccounts]);
  const threadEmails=useMemo(()=>{
    if(!threadResult||threadResult.seed!==selectedId)return undefined;
    const threadLocations=emails.filter(e=>e.account===threadAccount&&e.remote&&threadResult.keys.has(JSON.stringify([e.remote.folder,e.remote.validity,e.remote.uid])));
    const linkedIds=new Set(threadLocations.map(e=>e.id));
    const messageIds=new Set(threadLocations.map(e=>e.messageId).filter(Boolean));
    return emails.filter(e=>e.account===threadAccount&&(linkedIds.has(e.id)||(e.folder==="local-sent"&&!!e.inReplyTo&&messageIds.has(e.inReplyTo))));
  },[threadResult,selectedId,emails,threadAccount]);

  // SQLite owns the archive. Keep a small recent metadata cache plus active UI records.
  useEffect(()=>{
    if(!pageEnabled||pages.loading||pages.error)return;
    setEmails(old=>{
      const protectedIds=new Set<number>([...(selectedId==null?[]:[selectedId])]);
      const retained=old.filter(e=>!e.remote||protectedIds.has(e.id)||
        pageLocations.has(e.id)||historyLocations.has(JSON.stringify([e.account,e.remote.folder,e.remote.validity,e.remote.uid]))||
        (mailView==="dialog"&&threadResult?.seed===selectedId&&e.account===threadAccount&&
          threadResult.keys.has(JSON.stringify([e.remote.folder,e.remote.validity,e.remote.uid]))));
      const ids=new Set(retained.map(e=>e.id));
      const recent=old.filter(e=>!ids.has(e.id)).slice(-200);
      const keep=new Set([...ids,...recent.map(e=>e.id)]);
      return keep.size===old.length?old:old.filter(e=>keep.has(e.id));
    });
  },[pageEnabled,pages.loading,pages.error,pageLocations,selectedId,mailView,threadResult,threadAccount,historyLocations]);

  const [folderCounts,setFolderCounts]=useState<Record<string,number>>({});
  const [cachedUnread,setCachedUnread]=useState<number|null>(null);
  const unreadSignature=useMemo(()=>JSON.stringify(emails.filter(e=>e.remote&&e.folder==="inbox").map(e=>[e.id,e.unread])),[emails]);
  const scheduleCounts=useRef<()=>void>(()=>{});
  useEffect(()=>{
    let active=true;
    let running=false;
    let dirty=false;
    const unlisteners:(()=>void)[]=[];
    setCachedUnread(null);
    const refresh=async()=>{
      if(!active)return;
      if(running){dirty=true;return;}
      running=true;
      try{
        const counts=await fetchFolderCounts(savedAccounts);
        if(active){const next=Object.fromEntries(counts.flatMap(a=>a.folders.map(f=>[JSON.stringify([a.login,f.folder]),f.unread])));setFolderCounts(old=>retainEqualCounters(old,next));}
        if(active)setCachedUnread(counts.reduce((sum,account)=>sum+account.folders.reduce((n,f)=>n+(f.folder.toUpperCase()==="INBOX"?f.unread:0),0),0));
      }catch(error){
        if(active)console.error("Folder counts unavailable",error);
      }finally{
        running=false;
        if(active&&dirty){dirty=false;schedule();}
      }
    };
    // Aggregate flag and arrival bursts across animation frames, not once per frame.
    // The existing scheduler has a fixed deadline, so continuous archive events cannot starve the count.
    const scheduler=createRefreshScheduler(()=>void refresh(),350);
    const schedule=()=>{if(active)scheduler.schedule();};
    const reconcile=()=>{if(document.visibilityState==="visible")schedule();};
    scheduleCounts.current=schedule;
    void refresh();
    for(const event of ["new-email","mail-flags","imap-cache-reset","mail-locations-changed"]){
      void listen(event,schedule).then(off=>{if(active)unlisteners.push(off);else off();}).catch(console.error);
    }
    const timer=window.setInterval(reconcile,60000);
    window.addEventListener("focus",reconcile);
    document.addEventListener("visibilitychange",reconcile);
    return()=>{active=false;scheduleCounts.current=()=>{};scheduler.cancel();window.clearInterval(timer);window.removeEventListener("focus",reconcile);document.removeEventListener("visibilitychange",reconcile);unlisteners.forEach(off=>off());};
  },[savedAccounts]);
  useEffect(()=>{scheduleCounts.current();},[unreadSignature]);
  const unreadCount = cachedUnread ?? emails.filter(
    (email) => email.folder === "inbox" && email.unread
  ).length;

  const manualUnread=useRef<number|null>(null);
  const readInFlight=useRef(new Map<number,Promise<unknown>>());
  useLayoutEffect(()=>{
    const ids=new Set<number>(selectedId==null?[]:[selectedId]);
    visibleMailIds.current=ids;
    hydrationCache.current?.cancelInactiveReaderLoads(ids);
    setEmails(old=>releaseInactiveMailBodies(old,ids));
  },[selectedId,mailView,conversationScope]);

  const applyHydratedMail=useCallback((id:number,key:string,data:HydratedMail)=>{
    setEmails(previous=>{
      let changed=false;
      const next=previous.map(item=>{
        if(item.id!==id||mailCacheKey(item)!==key)return item;
        const updated=releaseInactiveMailBody(applyMailHydration(item,data),visibleMailIds.current);
        if(updated===item)return item;
        changed=true;
        return updated;
      });
      return changed?next:previous;
    });
  },[]);

  const downloadMailBody=useCallback((email:Email,owner:ImapConfig,key:string)=>{
    const cache=hydrationCache.current!;
    const existing=bodyInFlight.current.get(key);
    if(existing)return existing;
    const generation=cache.generationOf(email.id);
    const run=async()=>{
      try{
        const body=await invoke<{text:string;html:string|null}>("read_email",{...owner,...email.remote,retainOriginal:false});
        if(!cache.isCurrentGeneration(email.id,generation))return;
        // Render the returned text immediately. Attachments and segment metadata
        // are refreshed separately, and cannot hold up the reader.
        const current=emailsRef.current.find(item=>item.id===email.id&&mailCacheKey(item)===key);
        if(!current)return;
        const partial:HydratedMail={text:body.text,html:body.html,segments:body.text?[{kind:"body",text:body.text}]:[],attachments:current.attachments??[],body_cached:true,attachment_error:current.attachmentError};
        cache.set(current,partial,new Set(visibleMailIds.current));
        applyHydratedMail(email.id,key,partial);
        const data=await invoke<HydratedMail>("hydrate_mail",{host:owner.host,port:owner.port,login:owner.login,...email.remote}).catch(error=>{console.warn("Mail metadata refresh failed",error);return null;});
        if(!data)return;
        if(!cache.isCurrentGeneration(email.id,generation))return;
        const protectedIds=new Set(visibleMailIds.current);
        const cached=cache.updateIfCached(email,data,protectedIds);
        if(cached||emailsRef.current.some(item=>item.id===email.id&&mailCacheKey(item)===key)){
          applyHydratedMail(email.id,key,data);
        }
      }catch(error){
        console.error("Mail body download failed",error);
        if(cache.isCurrentGeneration(email.id,generation)){
          setEmails(previous=>{
            let changed=false;
            const next=previous.map(item=>{
              if(!visibleMailIds.current.has(email.id)||item.id!==email.id||mailCacheKey(item)!==key||item.bodyPending===false)return item;
              changed=true;
              return {...item,body:"Не удалось загрузить письмо. Откройте его повторно.",bodyPending:false};
            });
            return changed?next:previous;
          });
          cache.invalidate(email.id);
        }
      }
    };
    const task=run();
    bodyInFlight.current.set(key,task);
    const cleanup=()=>{if(bodyInFlight.current.get(key)===task)bodyInFlight.current.delete(key);};
    void task.then(cleanup,cleanup);
    return task;
  },[applyHydratedMail]);

  const loadMail=useCallback((email:Email)=>{
    if(!email.remote)return;
    const owner=savedAccounts.find(a=>a.login===email.account);
    if(!owner)return;
    const cache=hydrationCache.current!;
    visibleMailIds.current.add(email.id);
    const key=mailCacheKey(email);
    void cache.load(
      email,
      ()=>invoke<HydratedMail>("hydrate_mail",{host:owner.host,port:owner.port,login:owner.login,...email.remote}),
      new Set(visibleMailIds.current),
      true,
    ).then(result=>{
      if(result.stale)return;
      const current=emailsRef.current.find(item=>item.id===email.id);
      if(!current||mailCacheKey(current)!==key)return;
      applyHydratedMail(email.id,key,result.data);
      if(!result.data.body_cached&&visibleMailIds.current.has(email.id))void downloadMailBody(email,owner,key);
    }).catch(error=>{
      console.error("Mail hydration failed",error);
      // A local read failure must not leave the UI in an eternal loading state.
      setEmails(previous=>previous.map(item=>visibleMailIds.current.has(email.id)&&item.id===email.id&&mailCacheKey(item)===key&&item.bodyPending!==false?{...item,body:"Не удалось загрузить письмо. Откройте его повторно.",bodyPending:false}:item));
    });
  },[savedAccounts,applyHydratedMail,downloadMailBody]);

  // If a real IMAP location changes while a selected message is loading, load
  // the new location. Mere flag changes do not retrigger content reads.
  const selectedLoadKey=selectedEmail?.remote?mailCacheKey(selectedEmail):"";
  useEffect(()=>{
    if(!selectedLoadKey)return;
    const current=emailsRef.current.find(item=>mailCacheKey(item)===selectedLoadKey);
    if(current)loadMail(current);
  },[selectedLoadKey,loadMail]);

  const [mailRevealKey,setMailRevealKey]=useState(0);
  const openAiSearchEmail = useCallback((login: string, header: unknown, attachmentId?:number) => {
    const h = header as Partial<IncomingHeader> | null;
    const owner = savedAccounts.find(a=>a.login===login);
    if(!owner||!h||typeof h.folder!=="string"||!Number.isInteger(h.uid)||!Number.isInteger(h.validity)||typeof h.sender!=="string"||typeof h.date!=="string"){
      void dialogs.alert({title:"Не удалось открыть письмо",message:"В локальном архиве нет доступного заголовка или почтового аккаунта этого письма.",tone:"error"});
      return;
    }
    const localId=typeof h.local_id==="number"&&h.local_id>0?h.local_id:undefined;
    const existing=emailsRef.current.find(e=>e.account===login&&e.remote?.folder===h.folder&&e.remote?.uid===h.uid&&e.remote?.validity===h.validity);
    const location=h.local_folder||existing?.localFolder||h.folder;
    const incoming=fromHeader({...h,local_folder:location} as IncomingHeader,login,localId??existing?.id??--nextId.current);
    const converted=existing?{...existing,...incoming,body:existing.body,html:existing.html,segments:existing.segments,bodyPending:existing.bodyPending,attachments:existing.attachments,attachmentError:existing.attachmentError,attachment:existing.attachment??incoming.attachment}:incoming;
    const target:Folder=location.toUpperCase()==="INBOX"?`account:${login}`:`mailbox:${JSON.stringify([login,location])}`;
    setReturnOrigin(mailOrigin(sourceWorkspace({search:aiSearchOpen,crm:crmOpen,control:controlOpen,analytics:analyticsOpen}),converted));
    setControlFocusAttachment(attachmentId??null);
    setSession(owner);
    setFolder(target);
    setSearch("");setDebouncedSearch("");setFilters({...EMPTY_SEARCH_FILTERS,labels:[]});setActiveLabelId(null);setSearchNotice("");
    setSelectedIds([]);manualUnread.current=null;
    setMailView("mail");setReadingFocus(false);
    setEmails(old => [converted,...old.filter(item=>item.id!==converted.id&&item.id!==existing?.id)]);
    setSelectedId(converted.id);setMailRevealKey(v=>v+1);
    setCrmOpen(false);setAnalyticsOpen(false);setControlOpen(false);
    setAiSearchOpen(false);
  }, [savedAccounts,dialogs,crmOpen,controlOpen,analyticsOpen,aiSearchOpen]);
  const handleSelect = useCallback((email: Email) => {
    manualUnread.current=null;
    if(email.localDraft){setInitialDraft(email.localDraft);setComposeOpen(true);}
    setSelectedId(email.id);
    // The selected-location effect handles a changed selection. Explicitly
    // reload only when clicking the already selected message (manual retry).
    if(selectedId===email.id)loadMail(email);
  }, [loadMail,selectedId]);

  useEffect(() => {
    if (!selectedEmail?.unread || !session || manualUnread.current===selectedEmail.id) return;
    const {id, remote} = selectedEmail;
    const owner=accounts.find(a=>a.login===selectedEmail.account);
    if(remote&&!owner)return;
    const timer = window.setTimeout(() => {
      if(manualUnread.current===id)return;
      if(!remote)setEmails(previous=>previous.map(e=>e.id===id?{...e,unread:false}:e));
      const mark = remote ? invoke("mark_read", {...owner, ...remote}) : Promise.resolve();
      readInFlight.current.set(id,mark);
      void mark.catch(console.error).finally(()=>{if(readInFlight.current.get(id)===mark)readInFlight.current.delete(id);});
    }, 0);
    return () => window.clearTimeout(timer);
  }, [selectedId, selectedEmail?.unread, session, accounts]);

  const handleUnread=useCallback(async(id:number)=>{
    const email=emails.find(e=>e.id===id);
    if(!email)return;
    const owner=accounts.find(a=>a.login===email.account);
    if(email.remote&&!owner){void dialogs.alert({title:"Аккаунт не подключён",message:"Подключите почтовый аккаунт в настройках.",tone:"warning"});return;}
    if(selectedId===id)manualUnread.current=id;
    if(!email.remote)setEmails(old=>old.map(e=>e.id===id?{...e,unread:true}:e));
    try{
      await readInFlight.current.get(id)?.catch(()=>{});
      if(email.remote&&owner)await invoke("mark_unread",{...owner,...email.remote});

    }catch(error){if(manualUnread.current===id)manualUnread.current=null;void dialogs.alert({title:"Не удалось отметить письмо непрочитанным",message:String(error),tone:"error"});}
  },[emails,accounts,selectedId,dialogs]);

  const handleRead=useCallback(async(id:number)=>{
    const email=emails.find(e=>e.id===id);
    if(!email)return;
    const owner=accounts.find(a=>a.login===email.account);
    if(email.unread&&email.remote&&!owner){void dialogs.alert({title:"Аккаунт не подключён",message:"Подключите почтовый аккаунт в настройках.",tone:"warning"});return;}
    if(selectedId===id)manualUnread.current=null;
    setEmails(old=>old.map(e=>e.id===id?{...e,unread:false}:e));
    try{
      await readInFlight.current.get(id)?.catch(()=>{});
      if(email.remote&&owner)await invoke("mark_read",{...owner,...email.remote});
    }catch(error){setEmails(old=>old.map(e=>e.id===id?{...e,unread:true}:e));void dialogs.alert({title:"Не удалось отметить письмо прочитанным",message:String(error),tone:"error"});}
  },[emails,accounts,selectedId,dialogs]);

  const handleStar = useCallback(async (id: number) => {
    const email=emails.find(e=>e.id===id);
    if(!email)return;
    const starred=!email.starred;
    const owner=accounts.find(a=>a.login===email.account);
    if(email?.remote&&!owner){void dialogs.alert({title:"Аккаунт не подключён",message:"Для изменения флага требуется подключение аккаунта.",tone:"warning"});return;}
    if(!email.remote)setEmails((previous) =>
      previous.map((email) =>
        email.id === id
          ? { ...email, starred }
          : email
      )
    );
    if(email.remote&&owner){try{await invoke("mark_star",{...owner,...email.remote,starred});}catch(e){console.error(e);}}
  }, [emails,accounts]);

  const handleMove = useCallback(async (id:number,targetFolder:Folder)=>{
    const email=emails.find(e=>e.id===id);
    if(!email)return;
    if(targetFolder==="trash"){void dialogs.notify("Удаление временно отключено для защиты писем на сервере.","warning");return;}
    if(targetFolder==="archive"){void dialogs.notify("Архивирование временно отключено для защиты писем на сервере.","warning");return;}
    if(!email.remote){void dialogs.notify("Перемещение локальных черновиков пока недоступно.","warning");return;}
    const owner=savedAccounts.find(a=>a.login===email.account);
    if(!owner){void dialogs.alert({title:"Аккаунт не подключён",message:"Для перемещения подключите аккаунт.",tone:"warning"});return;}
    const scoped=targetFolder.startsWith("mailbox:")?JSON.parse(targetFolder.slice(8)) as [string,string]:null;
    if(scoped&&scoped[0]!==owner.login){void dialogs.notify("Перемещение между аккаунтами пока недоступно.","warning");return;}
    const special:Record<string,string>={archive:"archive",sent:"sent",drafts:"drafts",spam:"junk"};
    const target=scoped?.[1]??(targetFolder==="inbox"?"INBOX":remoteFolders.find(f=>f.account===owner.login&&f.attributes.some(a=>a.toLowerCase().replace(/^\\\\/,"")===special[targetFolder]))?.name);
    if(!target){void dialogs.alert({title:"Папка не найдена",message:"Папка назначения не найдена на сервере.",tone:"error"});return;}
    const targetInfo=remoteFolders.find(f=>f.account===owner.login&&f.name===target);
    if(targetInfo&&(targetInfo.attributes.some(a=>/archive/i.test(a))||/(^|[/.])(archive|archives|архив)$/i.test(targetInfo.name))){void dialogs.notify("Архивирование временно отключено для защиты писем на сервере.","warning");return;}
    if(target===email.localFolder)return;
    try{
      const item=await invoke<IncomingHeader & {account:string}>("enqueue_mail_move",{localId:email.id,target});
      invalidateMailHydration(email.id);
      receive.current(item);
      void loadMoveJobs();
    }catch(error){void dialogs.alert({title:"Перемещение не сохранено",message:String(error),tone:"error"});}
  },[emails,savedAccounts,remoteFolders,dialogs,invalidateMailHydration,loadMoveJobs]);

  const handleToggleLabel=useCallback(async(mailId:number,labelId:number,add:boolean)=>{
    const mailIds=selectedIds.length>1&&selectedIds.includes(mailId)?selectedIds:[mailId];
    try{
      await invoke("set_mail_labels",{mailIds,add:add?[labelId]:[],remove:add?[]:[labelId]});
      if(add){
        const next=[labelId,...recentLabels.filter(id=>id!==labelId)].slice(0,5);
        setRecentLabels(next);
        void invoke("save_setting",{key:"recent-labels",payload:JSON.stringify(next)}).catch(()=>{});
      }
      setLabelsVersion(v=>v+1);
      void loadLabelCounts();
      if(folder==="urgent"||(effectiveFilters.labels?.length??0)>0)setFolderRefresh(v=>v+1);
    }catch(e){void dialogs.alert({title:"Не удалось изменить метки",message:String(e),tone:"error"});}
  },[selectedIds,recentLabels,loadLabelCounts,folder,effectiveFilters.labels?.length,dialogs]);
  const handleUrgent=useCallback(async(email:Email)=>{
    try{
      const label=await invoke<Label>("ensure_urgent_label");
      const rows=await invoke<{mail_id:number;labels:Label[]}[]>("labels_for_mails",{mailIds:[email.id]});
      const assigned=(rows[0]?.labels??[]).some(item=>item.id===label.id);
      await loadLabels();
      await handleToggleLabel(email.id,label.id,!assigned);
    }catch(e){void dialogs.alert({title:"Не удалось изменить срочность",message:String(e),tone:"error"});}
  },[loadLabels,handleToggleLabel,dialogs]);
  async function createLabel(name:string,color:string){
    const created=await invoke<Label>("save_label",{name,color});
    await loadLabels();
    void loadLabelCounts();
    return created;
  }
  async function updateLabel(label:Label){
    await invoke("save_label",{id:label.id,name:label.name,color:label.color});
    await loadLabels();
    setFolderRefresh(v=>v+1);
  }
  async function deleteLabel(label:Label){
    await invoke("delete_label",{id:label.id});
    await loadLabels();
    void loadLabelCounts();
    setLabelsVersion(v=>v+1);
    setFilters(prev=>({...prev,labels:(prev.labels??[]).filter(id=>id!==label.id)}));
    if(activeLabelId===label.id)setActiveLabelId(null);
    if(folder==="urgent"){setFolder("all-inbox");setSelectedId(null);}
    setSelectedIds(prev=>prev.filter(id=>emails.some(e=>e.id===id)));
    setFolderRefresh(v=>v+1);
  }
  function selectLabel(label:Label|null){
    setActiveLabelId(label?.id??null);
    if(folder==="urgent")setFolder("all-inbox");
    setFilters(prev=>({...prev,labels:label?[label.id]:[]}));
    setSearch("");
    setDebouncedSearch("");
    setSelectedId(null);
  }
  function handleFiltersChange(next:SearchFilters){
    setFilters(next);
    const nextQuery=next.query??"";
    if(nextQuery!==search){setSearch(nextQuery);}
    const labelList=next.labels??[];
    if(labelList.length!==1||labelList[0]!==activeLabelId)setActiveLabelId(null);
  }
  async function reloadFolders(acct:ImapConfig){
    const items=await invoke<RemoteFolder[]>("list_folders",{host:acct.host,port:acct.port,login:acct.login,password:acct.password});
    setRemoteFolders(old=>[...old.filter(f=>f.account!==acct.login),...items.map(f=>({...f,account:acct.login}))]);
    setFolderRefresh(v=>v+1);
  }
  async function createFolder(accountLogin:string,parent:string,name:string,delimiter:string){
    const acct=savedAccounts.find(a=>a.login===accountLogin);
    if(!acct?.password)throw Error("Пароль аккаунта недоступен. Переподключите аккаунт в настройках.");
    await invoke("create_imap_folder",{host:acct.host,port:acct.port,login:acct.login,password:acct.password,parent,delimiter,name});
    await reloadFolders(acct);
  }
  async function renameFolder(accountLogin:string,oldName:string,newName:string,delimiter:string){
    const acct=savedAccounts.find(a=>a.login===accountLogin);
    if(!acct?.password)throw Error("Пароль аккаунта недоступен. Переподключите аккаунт в настройках.");
    await invoke("rename_imap_folder",{host:acct.host,port:acct.port,login:acct.login,password:acct.password,delimiter,oldName,newName});
    await reloadFolders(acct);
    const prefix=oldName+delimiter;
    const nextFolder=(value?:string)=>!value?undefined:value===oldName?newName:value.startsWith(prefix)?newName+value.slice(oldName.length):undefined;
    setEmails(old=>old.map(e=>{
      if(e.account!==accountLogin)return e;
      const next=nextFolder(e.localFolder??e.remote?.folder);
      if(!next)return e;
      const folderKey=next.toUpperCase()==="INBOX"?"inbox":`mailbox:${JSON.stringify([accountLogin,next])}` as Folder;
      return {...e,localFolder:next,folder:folderKey,remote:e.remote?{...e.remote,folder:next}:undefined};
    }));
    if(folder.startsWith("mailbox:")){
      const [login,current]=JSON.parse(folder.slice(8)) as [string,string];
      const next=login===accountLogin?nextFolder(current):undefined;
      if(next)setFolder(`mailbox:${JSON.stringify([login,next])}`);
    }
    setFolderRefresh(v=>v+1);
  }
  function handleFolderChange(nextFolder: Folder) {
    if(nextFolder.startsWith("account:") || nextFolder.startsWith("mailbox:")) {
      const login=nextFolder.startsWith("account:")?nextFolder.slice(8):(JSON.parse(nextFolder.slice(8)) as [string,string])[0];
      const owner=savedAccounts.find(a=>a.login===login);if(owner)setSession(owner);
    }
    setFolder(nextFolder);
    setSelectedId(null);
    setSelectedIds([]);
    setSearch("");
    setDebouncedSearch("");
    setFilters({...EMPTY_SEARCH_FILTERS,labels:[]});
    setActiveLabelId(null);
    setSearchNotice("");
    clearAllFresh();
  }

  async function handleConnected(nextConfig:ImapConfig, rememberPassword:boolean){
    if(savedAccounts.some(a=>a.login===nextConfig.login&&a.login!==editing))throw Error("Аккаунт уже добавлен");
    if(rememberPassword)await invoke("store_password",{login:nextConfig.login,password:nextConfig.password});else await invoke("forget_password",{login:nextConfig.login});
    await persistAccounts([...savedAccounts.filter(a=>a.login!==editing&&a.login!==nextConfig.login),{...nextConfig,password:rememberPassword?nextConfig.password:""}]);
    if(editing&&editing!==nextConfig.login)await invoke("forget_password",{login:editing});
    setAccounts(old=>[...old.filter(a=>a.login!==editing&&a.login!==nextConfig.login),nextConfig]);
    if(editing&&editing!==nextConfig.login){setEmails(old=>old.filter(e=>e.account!==editing));setRemoteFolders(old=>old.filter(f=>f.account!==editing));}
    setSession(nextConfig);setConnected(true);setConnectOpen(false);setFolder("all-inbox");setSelectedId(null);
    setConfig(INITIAL_CONFIG);setEditing(null);
  }

  const handleCompose = useCallback(() => {
    setInitialDraft({ ...EMPTY_DRAFT });
    setComposeOpen(true);
  }, []);

  const [inlineReplies,setInlineReplies]=useState<Record<number,Draft>>({});
  const [inlineError,setInlineError]=useState("");
  const [inlineSaving,setInlineSaving]=useState(false);
  const inlineSendLock=useRef(false);
  const inlineAccount=selectedId!==null?inlineReplies[selectedId]?.accountKey?.replace(/^smtp:/,"")??"":"";
  const inlineQueue=useRef<Promise<void>>(Promise.resolve());
  const inlineSaved=useRef(new Map<string,string>());
  const [inlineSaveStatus,setInlineSaveStatus]=useState("");
  const [inlineOperations,setInlineOperations]=useState<Record<number,string>>({});
  const inlinePending=Object.keys(inlineOperations).length;
  const mailStatus=useMemo<MailStatus>(()=>computeMailStatus({
    savedAccounts,
    activeLogins:accounts.map(a=>a.login),
    syncProgress,
    remoteFolders,
    outbox:outboxOperations,
    moveJobs,
    inlinePending,
    online,
  }),[savedAccounts,accounts,syncProgress,remoteFolders,outboxOperations,moveJobs,inlinePending,online]);

  const [inlineStatuses,setInlineStatuses]=useState<Record<number,string>>({});
  const [inlineTracked,setInlineTracked]=useState<Record<number,string>>({});
  const [inlineCopyBusy,setInlineCopyBusy]=useState<string|null>(null);
  const inlineCopyLock=useRef(false);
  const inlineStatusFor=(id:number)=>outboxOperations.find(o=>o.operation_id===inlineTracked[id])?.status??inlineStatuses[id]??"";
  const inlineOperationError=(id:number)=>outboxOperations.find(o=>o.operation_id===inlineTracked[id])?.error;
  const [inlineSignatures,setInlineSignatures]=useState<Signature[]>([]);
  const [inlineSignaturesFor,setInlineSignaturesFor]=useState("");
  useEffect(()=>{
    setInlineSignatures([]);setInlineSignaturesFor("");
    if(!inlineAccount)return;
    let active=true;
    void invoke<Signature[]>("list_signatures",{account:"smtp:"+inlineAccount}).then(rows=>{if(active){setInlineSignatures(rows);setInlineSignaturesFor(inlineAccount);}}).catch(()=>{if(active){setInlineSignatures([]);setInlineSignaturesFor(inlineAccount);}});
    return ()=>{active=false;};
  },[inlineAccount]);
  useEffect(()=>{
    if(selectedId===null||!inlineAccount||inlineSignaturesFor!==inlineAccount)return;
    const draft=inlineReplies[selectedId];
    if(!draft||draft.signatureId!==undefined)return;
    const ctx=draft.signatureContext??"reply";
    const chosen=inlineSignatures.find(s=>ctx==="reply"?s.isDefaultReply:ctx==="forward"?s.isDefaultForward:s.isDefaultNew);
    setInlineReplies(old=>old[selectedId]&&old[selectedId].signatureId===undefined?{...old,[selectedId]:{...old[selectedId],signatureId:chosen?.id??""}}:old);
  },[selectedId,inlineReplies,inlineAccount,inlineSignatures,inlineSignaturesFor]);
  async function markReplyAccepted(email:Email){
    const owner=accounts.find(a=>a.login===email.account);
    if(!owner||!email.remote)return;
    try{
      await invoke("mark_answered",{...owner,...email.remote});

    }catch(e){console.error("Ответ отправлен, но IMAP-флаг не установлен",e);}
  }
  useEffect(()=>{
    let disposed=false;
    let off:(()=>void)|undefined;
    void listen<string>("smtp-accepted",({payload})=>{
      const latest=emailsRef.current;
      const copy=latest.find(e=>e.outgoingId===payload);
      if(!copy?.inReplyTo)return;
      const originals=latest.filter(e=>e.account===copy.account&&e.messageId===copy.inReplyTo&&e.remote);
      if(originals.length!==1)return;
      const original=originals[0];
      const owner=accountsRef.current.find(a=>a.login===original.account);
      if(!owner||!original.remote)return;
      void invoke("mark_answered",{...owner,...original.remote}).catch(e=>console.error("Ответ отправлен, но IMAP-флаг не установлен",e));
    }).then(unlisten=>{if(disposed)unlisten();else off=unlisten;}).catch(console.error);
    return()=>{disposed=true;off?.();};
  },[]);
  async function sendInline(email:Email,draft:Draft){
    if(inlineSendLock.current||inlineOperations[email.id])return;
    const account=savedAccounts.find(a=>JSON.stringify([a.host,a.port,a.login])===inlineAccount);
    if(!account){setInlineError("Выберите аккаунт отправителя");return;}
    inlineSendLock.current=true;setInlineSaving(true);setInlineError("");
    try{if(!await confirmInvoiceSend(dialogs,inlineAccount,email.messageId,draft.to,draft.attachments)){inlineSendLock.current=false;setInlineSaving(false);return;}}catch{inlineSendLock.current=false;setInlineSaving(false);return;}
    const operationId=crypto.randomUUID();
    setInlineOperations(old=>({...old,[email.id]:operationId}));
    try{
      await inlineQueue.current.catch(()=>{});
      const split=(v:string)=>v.split(/[;,]/).map(x=>x.trim()).filter(Boolean);
      const references=[email.references,email.messageId].filter(Boolean).join(" ");
      const submission=await invoke<{operation_id:string;status:string}>("send_smtp_message",{accountKey:"smtp:"+inlineAccount,operationId,draftId:draft.id,draft:{to:split(draft.to),cc:split(draft.cc),bcc:split(draft.bcc),subject:draft.subject,body:draft.body,html:draft.html??textToHtml(draft.body),signature_id:draft.signatureId===undefined?null:draft.signatureId,in_reply_to:email.messageId??null,references:references||null,attachments:draft.attachments??[]}});
      const status=submission.status;
      setInlineOperations(old=>({...old,[email.id]:submission.operation_id}));
      setInlineTracked(old=>({...old,[email.id]:submission.operation_id}));
      setInlineStatuses(old=>({...old,[email.id]:status}));
      if(["queued","sending","accepted","append_pending","synced"].includes(status)){void refreshLocalSent(submission.operation_id);setEmails(old=>old.filter(e=>e.localDraft?.id!==draft.id));closeInline(email.id);if(draft.id)inlineSaved.current.delete(draft.id);void loadOutbox();}
    }catch(e){
      try{
        const saved=await invoke<{operation_id:string;status:string}|null>("outgoing_draft_submission",{draftId:draft.id});
        if(saved){setInlineOperations(old=>({...old,[email.id]:saved.operation_id}));setInlineTracked(old=>({...old,[email.id]:saved.operation_id}));void loadOutbox();setInlineStatuses(old=>({...old,[email.id]:saved.status}));}
        else {setInlineOperations(old=>{const next={...old};delete next[email.id];return next;});setInlineError("Отправка не начата: "+String(e));}
      }catch{setInlineError("Статус неизвестен. Проверьте журнал отправки.");}
    }
    finally{inlineSendLock.current=false;setInlineSaving(false);}
  }
  async function checkInline(email:Email,saveCopy=false){
    const operationId=inlineTracked[email.id]??inlineOperations[email.id];if(!operationId||inlineCopyLock.current)return;
    inlineCopyLock.current=true;setInlineCopyBusy(operationId);
    setInlineError("");
    try{const status=await invoke<string>(saveCopy?"save_sent_copy":"reconcile_sent_message",{operationId});setInlineStatuses(old=>({...old,[email.id]:status}));void loadOutbox();if(status==="synced"||status==="accepted"||status==="append_pending"){void refreshLocalSent();void markReplyAccepted(email);const draftId=inlineReplies[email.id]?.id;setEmails(old=>old.filter(e=>!draftId||e.localDraft?.id!==draftId));closeInline(email.id);if(draftId)inlineSaved.current.delete(draftId);setInlineOperations(old=>{const next={...old};delete next[email.id];return next;});}}
    catch(e){setInlineError(String(e));void loadOutbox();}
    finally{inlineCopyLock.current=false;setInlineCopyBusy(null);}
  }
  useEffect(()=>{
    const completed=Object.entries(inlineOperations).filter(([,op])=>outboxOperations.some(o=>o.operation_id===op&&["accepted","append_pending","synced"].includes(o.status)));
    if(!completed.length)return;
    for(const [id] of completed){const original=emailsRef.current.find(e=>e.id===Number(id));if(original)void markReplyAccepted(original);closeInline(Number(id));}
    setInlineOperations(old=>{const next={...old};for(const [id,op] of completed)if(next[Number(id)]===op)delete next[Number(id)];return next;});
  },[outboxOperations,inlineOperations]);
  const quoteLoading=useRef(false);
  const quoteContext=useRef({selectedId,composeOpen});
  useLayoutEffect(()=>{quoteContext.current={selectedId,composeOpen};},[selectedId,composeOpen]);
  const handleReply = useCallback((email:Email,mode:"reply"|"all"|"forward")=>{
    const forward=mode==="forward";
    const own=new Set(accounts.map(a=>a.login.trim().toLowerCase()));
    const unique=(values:string[])=>[...new Map(values.filter(v=>v.trim()&&!own.has(v.trim().toLowerCase())).map(v=>[v.trim().toLowerCase(),v.trim()])).values()];
    const outgoing=own.has(email.address.trim().toLowerCase());
    const primary=unique(outgoing?(email.to??[]):email.replyTo?.length?email.replyTo:[email.address]);
    const copies=mode==="all"?unique([...(email.to??[]),...(email.cc??[])]).filter(v=>!primary.some(p=>p.toLowerCase()===v.toLowerCase())):[];
    const owner=accounts.find(a=>a.login===email.account);
    const accountKey=owner?`smtp:${JSON.stringify([owner.host,owner.port,owner.login])}`:undefined;
    const draft:Draft={id:crypto.randomUUID(),accountKey,inReplyTo:forward?undefined:email.messageId,references:forward?undefined:[email.references,email.messageId].filter(Boolean).join(" "),to:forward?"":primary.join(", "),cc:forward?"":copies.join(", "),bcc:"",subject:`${forward?"Fwd:":"Re:"} ${email.subject.replace(/^(?:(?:Re|Fwd):\s*)+/i,"").trim()}`,body:"",html:"",signatureContext:forward?"forward":"reply"};
    if(mode==="reply"&&email.id===selectedId){
      if(inlineOperations[email.id])return;
      setInlineTracked(old=>{const next={...old};delete next[email.id];return next;});
      setInlineReplies(old=>old[email.id]?old:{...old,[email.id]:draft});
      setInlineError("");
      setInlineStatuses(old=>{const next={...old};if(!inlineOperations[email.id])delete next[email.id];return next;});
    }else{
      const openWithBody=(body:string)=>{
        const quoted="\n\n---------- Исходное сообщение ----------\n"+body.split("\n").map(line=>"> "+line).join("\n");
        setInitialDraft({...draft,body:quoted,html:textToHtml(quoted)});
        setComposeOpen(true);
      };
      if(!email.remote||(!email.bodyPending&&email.body!=="Не удалось загрузить письмо. Откройте его повторно.")){openWithBody(email.body);return;}
      if(quoteLoading.current)return;
      if(!owner){void dialogs.alert({title:"Не удалось подготовить ответ",message:"Почтовый аккаунт недоступен.",tone:"error"});return;}
      quoteLoading.current=true;
      const seed=selectedId;
      const remote=email.remote;
      void (async()=>{
        try{
          const cache=hydrationCache.current!;
          const result=await cache.load(email,()=>invoke<HydratedMail>("hydrate_mail",{host:owner.host,port:owner.port,login:owner.login,...remote}),undefined,true);
          if(result.stale)return;
          if(quoteContext.current.selectedId!==seed||quoteContext.current.composeOpen)return;
          const body=result.data.body_cached?result.data.text:(await invoke<{text:string;html:string|null}>("read_email",{...owner,...remote,retainOriginal:false})).text;
          if(quoteContext.current.selectedId===seed&&!quoteContext.current.composeOpen)openWithBody(body);
        }catch(error){if(quoteContext.current.selectedId===seed&&!quoteContext.current.composeOpen)void dialogs.alert({title:"Не удалось подготовить исходное письмо",message:String(error),tone:"error"});}
        finally{quoteLoading.current=false;}
      })();
    }
  },[selectedId,accounts,inlineOperations,dialogs]);
  const inlineDraft=selectedId!==null?inlineReplies[selectedId]:undefined;
  const updateInline=(key:keyof Draft,value:string)=>{if(selectedId===null)return;setInlineReplies(old=>({...old,[selectedId]:{...old[selectedId], [key]:value}}));};
  const updateInlineBody=(html:string,text:string)=>{if(selectedId===null)return;setInlineReplies(old=>({...old,[selectedId]:{...old[selectedId],html,body:text}}));};
  const closeInline=(id:number)=>setInlineReplies(old=>{const next={...old};delete next[id];return next;});
  const inlineStatusSeq=useRef(0);
  async function addInlineFiles(emailId:number,files:FileList|File[]){
    const draft=inlineReplies[emailId];
    if(!draft||!(files instanceof FileList?files.length:files.length))return;
    try{
      const result=await addDraftAttachments(draft.attachments??[],files);
      if(result.error){setInlineError(result.error);return;}
      setInlineReplies(old=>old[emailId]?{...old,[emailId]:{...old[emailId],attachments:result.attachments}}:old);
      setInlineError("");
    }catch(e){setInlineError("Не удалось прикрепить файл: "+String(e));}
  }
  function removeInlineAttachment(emailId:number,index:number){
    setInlineReplies(old=>{
      const draft=old[emailId];if(!draft)return old;
      return {...old,[emailId]:{...draft,attachments:(draft.attachments??[]).filter((_,i)=>i!==index)}};
    });
  }
  function changeInlineAccount(emailId:number,account:string){
    setInlineReplies(old=>{
      const draft=old[emailId];if(!draft)return old;
      return {...old,[emailId]:{...draft,accountKey:account?"smtp:"+account:"",signatureId:undefined}};
    });
    setInlineError("");
  }
  function changeInlineSignature(emailId:number,signatureId:string){
    setInlineReplies(old=>{
      const draft=old[emailId];if(!draft)return old;
      return {...old,[emailId]:{...draft,signatureId}};
    });
  }
  async function insertInlineTemplate(emailId:number,template:MailTemplate,html:string,text:string,subject:string){
    const current=inlineReplies[emailId];if(!current)return;
    if(current.body.trim()&&!await dialogs.confirm({title:"Заменить текст шаблоном?",message:"Заменить уже написанный текст шаблоном «"+template.name+"»?",confirmLabel:"Заменить"}))return;
    let replaceSubject=false;
    if(subject&&!current.subject.trim())replaceSubject=true;
    else if(subject)replaceSubject=await dialogs.confirm({title:"Заменить тему?",message:"Тема письма будет заменена темой шаблона.",confirmLabel:"Заменить тему",cancelLabel:"Оставить текущую"});
    setInlineReplies(old=>{
      const draft=old[emailId];if(!draft)return old;
      return {...old,[emailId]:{...draft,html:sanitizeHtml(html)||textToHtml(text),body:text,subject:subject&&replaceSubject?subject:draft.subject}};
    });
  }

  function hasInlineContent(draft:Draft){
    return Boolean(draft.body.trim()||sanitizeHtml(draft.html??"").replace(/<[^>]*>/g,"").trim()||(draft.attachments??[]).length);
  }
  async function insertInlineAiDraft(email:Email){
    const current=inlineReplies[email.id];if(!current||aiBusy)return;
    if(hasInlineContent(current)&&!await dialogs.confirm({title:"Заменить текст AI-черновиком?",message:"Текущий текст черновика будет заменён локальным проектом ответа. Проверьте его перед отправкой.",confirmLabel:"Заменить"}))return;
    setAiBusy(true);
    try{
      const result=await invoke<{body:string;html?:string|null}>("ai_draft_reply",{mailId:email.id,mode:"reply",style:""});
      setInlineReplies(old=>{const draft=old[email.id];if(!draft)return old;return {...old,[email.id]:{...draft,body:result.body,html:result.html??textToHtml(result.body)}};});
    }catch(e){void dialogs.alert({title:"AI-черновик недоступен",message:String(e),tone:"warning"});}
    finally{setAiBusy(false);}
  }

  async function editInlineAiDraft(email:Email,instruction:string){
    const current=inlineReplies[email.id];if(!current||aiBusy||!instruction.trim())return;
    if(hasInlineContent(current)&&!await dialogs.confirm({title:"Заменить текст AI-редактированием?",message:"Текущий текст черновика будет заменён результатом редактирования. Проверьте его перед отправкой.",confirmLabel:"Заменить"}))return;
    setAiBusy(true);
    try{
      const result=await invoke<{body:string;html?:string|null;note?:string|null}>("ai_edit_draft",{mailId:email.id,text:current.body||current.html||"",instruction:instruction.trim(),style:null});
      setInlineReplies(old=>{const draft=old[email.id];if(!draft)return old;return {...old,[email.id]:{...draft,body:result.body,html:result.html??textToHtml(result.body)}};});
      setInlineSaveStatus(result.note?String(result.note):"Текст отредактирован AI; проверьте перед отправкой");
    }catch(e){void dialogs.alert({title:"AI-редактирование недоступно",message:String(e),tone:"warning"});}
    finally{setAiBusy(false);}
  }
  function persistInline(draft:Draft){
    if(!draft.id||(!hasInlineContent(draft)&&!inlineSaved.current.has(draft.id)))return Promise.resolve();
    const id=draft.id, snapshot=JSON.stringify(draft), seq=++inlineStatusSeq.current;
    setInlineSaveStatus("Сохранение…");
    const task=inlineQueue.current.catch(()=>{}).then(async()=>{
      if(inlineSaved.current.get(id)!==snapshot){
        await handleSaveDraft(draft,true);
        inlineSaved.current.set(id,snapshot);
      }
    });
    inlineQueue.current=task;
    return task.then(()=>{if(seq===inlineStatusSeq.current)setInlineSaveStatus("Сохранено");}).catch(e=>{if(seq===inlineStatusSeq.current)setInlineSaveStatus("Ошибка сохранения");setInlineError(String(e));throw e;});
  }
  useEffect(()=>{setInlineError("");setInlineSaveStatus("");},[selectedId]);
  useEffect(()=>{
    const timer=window.setTimeout(()=>{
      for(const [key,draft] of Object.entries(inlineReplies)){
        if(!inlineOperations[Number(key)]&&draft.id&&(hasInlineContent(draft)||inlineSaved.current.has(draft.id))&&inlineSaved.current.get(draft.id)!==JSON.stringify(draft))void persistInline(draft).catch(()=>{});
      }
    },1000);
    return ()=>window.clearTimeout(timer);
  },[inlineReplies,inlineOperations]);
  async function transferInline(email:Email,draft:Draft,expand:boolean){
    if(inlineSendLock.current||inlineOperations[email.id])return;
    inlineSendLock.current=true;setInlineSaving(true);
    try{
      await persistInline(draft);
      closeInline(email.id);
      if(draft.id)inlineSaved.current.delete(draft.id);
      if(expand){setInitialDraft(draft);setComposeOpen(true);}
    }catch(e){setInlineError(String(e));}
    finally{inlineSendLock.current=false;setInlineSaving(false);}
  }
  async function saveInline(emailId:number,draft:Draft){
    if(inlineSendLock.current||inlineOperations[emailId])return;
    try{await persistInline(draft);}
    catch(e){setInlineError(String(e));}
  }

  async function handleSaveDraft(draft: Draft, stay=false) {
    const storedDraft={...draft,id:draft.id??crypto.randomUUID()};
    const newEmail: Email = {
      localDraft:storedDraft,
      id: emails.find(e=>e.localDraft?.id===storedDraft.id)?.id??--nextId.current,
      timestamp: Date.now(),
      sender: draft.to || "Без получателя",
      address: draft.to,
      subject: draft.subject || "Без темы",
      preview: draft.body.slice(0, 160),
      body: draft.body,
      date: new Intl.DateTimeFormat("ru-RU", {
        hour: "2-digit",
        minute: "2-digit",
      }).format(new Date()),
      group: "Сегодня",
      avatar: "Ч",
      color: "#57677e",
      unread: false,
      starred: false,
      folder: "drafts",
    };

    const split=(value:string)=>value.split(/[;,]/).map(v=>v.trim()).filter(Boolean);
    await invoke("save_outgoing_draft",{id:storedDraft.id,accountKey:draft.accountKey??null,draft:{to:split(draft.to),cc:split(draft.cc),bcc:split(draft.bcc),subject:draft.subject,body:draft.body,html:draft.html??null,signature_id:draft.signatureId===undefined?null:draft.signatureId,in_reply_to:draft.inReplyTo??null,references:draft.references??null,attachments:draft.attachments??[]}});
    setEmails((previous) => [newEmail, ...previous.filter(e=>e.localDraft?.id!==storedDraft.id)]);
    if(stay)return;
    setComposeOpen(false);
    setFolder("drafts");
    setSearch("");
    setDebouncedSearch("");
    setSelectedId(newEmail.id);
  }

  // Keyboard-first. event.code работает независимо
  // от текущей языковой раскладки.
  useEffect(() => {
    function handleKeyDown(event: KeyboardEvent) {
      if (!connected || connectOpen || settingsOpen || composeOpen || journalOpen) return;

      if ((event.ctrlKey || event.metaKey) && !event.altKey && event.code === "KeyK") {
        event.preventDefault();
        setReadingFocus(false);
        toggleContact(false);
        requestAnimationFrame(()=>requestAnimationFrame(()=>document.getElementById("mail-search")?.focus()));
        return;
      }
      if (event.ctrlKey || event.metaKey || event.altKey) {
        return;
      }

      const target = event.target as HTMLElement | null;

      if (
        target?.closest(
          "input, textarea, select, [contenteditable=true]"
        )
      ) {
        return;
      }

      const currentIndex = visibleEmails.findIndex(
        (email) => email.id === selectedId
      );

      switch (event.code) {
        case "KeyJ": {
          event.preventDefault();

          const next = visibleEmails[
            Math.min(
              currentIndex + 1,
              visibleEmails.length - 1
            )
          ];

          if (next) handleSelect(next);
          break;
        }

        case "KeyK": {
          event.preventDefault();

          const previous = visibleEmails[
            Math.max(currentIndex - 1, 0)
          ];

          if (previous) handleSelect(previous);
          break;
        }

        case "KeyC":
          event.preventDefault();
          handleCompose();
          break;

        case "KeyR":
          if (selectedEmail) {
            event.preventDefault();
            handleReply(selectedEmail, "reply");
          }
          break;

        case "KeyA":
          if (selectedEmail) {
            event.preventDefault();
            handleReply(selectedEmail, "all");
          }
          break;

        case "KeyF":
          if (selectedEmail) {
            event.preventDefault();
            handleReply(selectedEmail, "forward");
          }
          break;

        case "KeyS":
          if (selectedEmail) {
            event.preventDefault();
            handleStar(selectedEmail.id);
          }
          break;

        case "Slash":
          event.preventDefault();
          document.getElementById("mail-search")?.focus();
          break;

        case "Escape":
          if(contactOpen)toggleContact(false);
          else if(readingFocus)setReadingFocus(false);
          else setSelectedId(null);
          break;
      }
    }

    window.addEventListener("keydown", handleKeyDown);

    return () =>
      window.removeEventListener("keydown", handleKeyDown);
  }, [
    connected,
    connectOpen,
    settingsOpen,
    composeOpen,
    journalOpen,
    visibleEmails,
    selectedId,
    selectedEmail,
    handleSelect,
    handleCompose,
    handleReply,
    handleMove,
    handleStar,
    contactOpen,
    readingFocus,
  ]);

  const ownAddresses=useMemo(()=>accounts.map(a=>a.login),[accounts]);
  const panelAccounts=useMemo(()=>savedAccounts.map(({host,port,login})=>({host,port,login})),[savedAccounts]);
  const clientAnalysisInFlight=useRef(new Map<string,Promise<string>>());
  const prepareClientDocuments=useCallback((emailId:number)=>{
    const email=emailsRef.current.find(e=>e.id===emailId);
    if(!email?.remote)return Promise.reject(new Error("Письмо недоступно"));
    const owner=savedAccounts.find(a=>a.login===email.account);
    if(!owner)return Promise.reject(new Error("Почтовый аккаунт недоступен"));
    const args={host:owner.host,port:owner.port,login:owner.login,...email.remote};
    const identity=JSON.stringify(args);
    const existing=clientAnalysisInFlight.current.get(identity);
    if(existing)return existing;
    const run=async()=>{
      // Body is displayed before this pipeline starts. INN from text is evaluated first.
      await invoke("prioritize_mail_text",args);
      if(!visibleMailIds.current.has(emailId))return "deferred";
      if(!email.attachments?.some(a=>/\.(docx?|pdf|xlsx?)$/i.test(a.filename)))return "no_documents";
      let status=await invoke<string>("prepare_client_documents",args);
      if(status==="download_required"){
        if(!visibleMailIds.current.has(emailId))return "deferred";
        await invoke("read_email",{...owner,...email.remote,retainOriginal:true});
        if(!visibleMailIds.current.has(emailId))return "deferred";
        status=await invoke<string>("prepare_client_documents",args);
        if(status==="download_required")throw new Error("Не удалось загрузить оригинал письма. Проверьте подключение и повторите.");
      }
      if(visibleMailIds.current.has(emailId)){
        const key=mailCacheKey(email);
        const data=await invoke<HydratedMail>("hydrate_mail",args);
        hydrationCache.current?.updateIfCached(email,data,new Set(visibleMailIds.current));
        applyHydratedMail(emailId,key,data);
      }
      return status;
    };
    const task=run();
    clientAnalysisInFlight.current.set(identity,task);
    const cleanup=()=>{if(clientAnalysisInFlight.current.get(identity)===task)clientAnalysisInFlight.current.delete(identity);};
    void task.then(cleanup,cleanup);
    return task;
  },[savedAccounts,applyHydratedMail]);
  const visibleAnalysisKey=selectedEmail?.remote&&selectedEmail.bodyPending===false&&selectedEmail.body!=="Не удалось загрузить письмо. Откройте его повторно."?JSON.stringify([selectedEmail.id,selectedEmail.account,selectedEmail.remote.folder,selectedEmail.remote.validity,selectedEmail.remote.uid]):"";
  const visibleAnalysisId=selectedEmail?.id;
  useEffect(()=>{
    if(!visibleAnalysisKey||visibleAnalysisId===undefined)return;
    let active=true;
    let timer:ReturnType<typeof setTimeout>|undefined;
    const run=()=>{void prepareClientDocuments(visibleAnalysisId).then(status=>{
      if(active&&status==="pending")timer=setTimeout(run,2000);
    }).catch(error=>{if(active)console.error("Visible mail analysis failed",error);});};
    run();
    return()=>{active=false;if(timer!==undefined)clearTimeout(timer);};
  },[visibleAnalysisKey,visibleAnalysisId,prepareClientDocuments]);
  const convertContactHeader=useCallback((header:unknown,login:string)=>fromHeader(header as IncomingHeader,login,0),[]);
  const closeContact=useCallback(()=>toggleContact(false),[toggleContact]);
  const openContact=useCallback(()=>toggleContact(true),[toggleContact]);
  const closeMailPane=useCallback(()=>{setSelectedId(null);setReadingFocus(false);},[]);
  const handleExportRemote=useCallback(async(email:Email,section:string,preview?:boolean)=>{
    const owner=savedAccounts.find(a=>a.login===email.account);
    if(!owner||!email.remote)throw new Error("Account unavailable");
    return invoke<boolean>("export_remote_attachment",{...owner,...email.remote,section,preview:preview??false});
  },[savedAccounts]);
  const requestContactCard=useCallback((address:string)=>{
    setInitialDraft({...EMPTY_DRAFT,to:address,subject:selectedEmail?.subject?`Re: ${selectedEmail.subject}`:"Карточка организации",body:"Добрый день!\n\nПришлите, пожалуйста, карточку вашей организации для выставления счёта.\n\nСпасибо!",inReplyTo:selectedEmail?.messageId,references:[selectedEmail?.references,selectedEmail?.messageId].filter(Boolean).join(" ")});
    setComposeOpen(true);
  },[selectedEmail]);
  const handleContactSelect=useCallback((email:Email)=>{
    const existing=emailsRef.current.find(e=> (email.id!==0&&e.id===email.id) || (email.remote&&e.account===email.account&&e.remote?.folder===email.remote.folder&&e.remote.validity===email.remote.validity&&e.remote.uid===email.remote.uid));
    if(existing){if(crmOpen)setReturnOrigin(mailOrigin("crm",existing));handleSelect(existing);return;}
    const entry=email.id!==0?email:{...email,id:--nextId.current};
    if(crmOpen)setReturnOrigin(mailOrigin("crm",entry));
    setEmails(old=>old.some(e=>e.id===entry.id)?old:[...old,entry]);
    handleSelect(entry);
  },[handleSelect,crmOpen]);
  const openRulesSettings=useCallback(()=>openSettings("rules"),[openSettings]);
  const handleCheck=useCallback((id:number,checked:boolean)=>{
    setSelectedIds(old=>checked?(old.includes(id)?old:[...old,id]):old.filter(v=>v!==id));
  },[]);
  const selectedMailLabels=selectedEmail?(mailLabels[selectedEmail.id]??EMPTY_LABELS):EMPTY_LABELS;

  if (initializing) {
    return (
      <main className="flex h-screen w-screen items-center justify-center bg-[var(--background)]">
        <div className="flex flex-col items-center gap-5">
          <div className="flex h-16 w-16 items-center justify-center rounded-2xl bg-[var(--accent)] text-2xl font-bold text-[var(--on-accent)]">
            B
          </div>

          <h1 className="text-xl font-semibold text-[var(--text)]">
            Barabachka
          </h1>

          <div className="h-6 w-6 animate-spin rounded-full border-2 border-[var(--border)] border-t-[var(--accent)]" />

          <p className="text-xs text-[var(--muted)]">
            Подключение к почтовому серверу...
          </p>
        </div>
      </main>
    );
  }

  const navigation = (
    <Sidebar onOpenGlobalSearch={()=>setAiSearchOpen(true)}
      activeFolder={folder}
      onDropEmail={handleMove}
      onFolderChange={next=>{setReturnOrigin(null);setCrmOpen(false);setAnalyticsOpen(false);setControlOpen(false);setReadingFocus(false);toggleContact(false);handleFolderChange(next);}}
      onSettings={() => setSettingsOpen(true)}
      onCompose={handleCompose}
      account={session?.login ?? config.login}
      connected={connected}
      unreadCount={unreadCount} folderCounts={folderCounts}
      remoteFolders={remoteFolders}
      accounts={savedAccounts.map(a=>a.login)}
      collapsed={crmOpen||analyticsOpen||controlOpen||workspaceFocus||collapsed}
      onExpandWorkspace={()=>{if(crmOpen||analyticsOpen||controlOpen){setCrmOpen(false);setAnalyticsOpen(false);setControlOpen(false);setReadingFocus(false);toggleContact(false);return;}setReadingFocus(false);toggleContact(false);if(!workspaceFocus){const group=groupRef.current;if(group){const sizes=group.getLayout();const target=Math.min(30,240/containerWidth*100);const delta=target-sizes[0];if(delta>0)group.setLayout([target,sizes[1],sizes[2]-delta]);}}}}
      onAddAccount={()=>{setSettingsOpen(true);editAccount();}}
      labels={orderedLabels}
      activeLabelId={activeLabelId}
      onLabelSelect={selectLabel}
      onCreateLabel={createLabel}
      onUpdateLabel={updateLabel}
      onCreateFolder={createFolder}
      onRenameFolder={renameFolder}
      mailStatus={mailStatus}
      onOpenJournal={()=>setJournalOpen(true)}
      onOpenDiagnostics={()=>{setSettingsTab("diagnostics");setSettingsOpen(true);}}
      crmOpen={crmOpen}
      onOpenCrm={openCrm}
      analyticsOpen={analyticsOpen}
      onOpenAnalytics={openAnalytics}
      controlOpen={controlOpen}
      onOpenControl={openControl}
      controlCount={controlCount}
      taskSummary={taskSummary}
      onOpenTasks={openTaskList}
      urgentCount={urgentCount}
      urgentLabel={urgentLabel}
    />
  );

  return (
    <main className="h-screen w-screen overflow-hidden bg-[var(--background)]">
      {/* Минимальная рабочая ширина 800px */}
      <div className="h-full w-full overflow-x-auto">
        <div
          ref={containerRef}
          className="h-full w-full min-w-[800px]"
        >
          {connected ? controlOpen ? (
            <div className="flex h-full w-full min-w-0">
              <div className="w-11 shrink-0 border-r border-[var(--border)]">
                {navigation}
              </div>
              <div className="h-full min-w-0 flex-1 overflow-hidden">
                <ControlWorkspace
                  key={taskNavigationKey}
                  navigationState={controlNavigation.current}
                  onNavigationState={value=>{controlNavigation.current=value;}}
                  initialTaskSeed={initialTaskSeed}
                  initialTaskStatus={initialTaskStatus}
                  taskSummary={taskSummary}
                  workManagerIds={workManagerIds}
                  accounts={savedAccounts.map(({host,port,login})=>({host,port,login}))}
                  onOpenMail={openAiSearchEmail}
                  onOpenDocument={openAiSearchEmail}
                  onOpenOrganization={id=>openCrm({tab:"orgs",id})}
                  focusCaseKey={controlFocusCaseKey}
                  onFocusHandled={()=>setControlFocusCaseKey(null)}
                />
              </div>
            </div>
          ) : analyticsOpen ? (
            <div className="flex h-full w-full min-w-0">
              <div className="w-11 shrink-0 border-r border-[var(--border)]">
                {navigation}
              </div>
              <div className="h-full min-w-0 flex-1 overflow-hidden">
                <AnalyticsWorkspace navigationState={analyticsNavigation.current} onNavigationState={value=>{analyticsNavigation.current=value;}} workManagerIds={workManagerIds} accounts={savedAccounts.map(({host,port,login})=>({host,port,login}))} onOpenMail={openAiSearchEmail} />
              </div>
            </div>
          ) : crmOpen ? (
            <div className="flex h-full w-full min-w-0">
              <div className="w-11 shrink-0 border-r border-[var(--border)]">
                {navigation}
              </div>
              <div className="h-full min-w-0 flex-1 overflow-hidden">
                <CrmWorkspace workManagerIds={workManagerIds} onSaveWorkManagerIds={saveWorkManagerIds} managerColors={managerColors} onSaveManagerColors={saveManagerColors} state={crmState} onStateChange={setCrmState} accounts={panelAccounts} convert={convertContactHeader} onSelectEmail={email=>{setCrmOpen(false);handleContactSelect(email);}} onOpenMail={openAiSearchEmail} onOpenDocument={openAiSearchEmail} onOpenControl={caseKey=>openControl(caseKey)} onCreateTask={openTaskEditor}/>
              </div>
            </div>
          ) : (
            <PanelGroup
              direction="horizontal"
              ref={groupRef}
              onLayout={handleWorkspaceLayout}
              className="h-full w-full"
            >
              {/* Левая панель */}
              <Panel
                id="sidebar"
                order={1}
                defaultSize={sidebarDefaultSize}
                minSize={sidebarMinSize}
                collapsible
                collapsedSize={44/containerWidth*100}
                onCollapse={()=>setCollapsed(true)}
                onExpand={()=>setCollapsed(false)}
                maxSize={sidebarMaxSize}
              >
                {navigation}
              </Panel>

              <PanelResizeHandle
               disabled={workspaceFocus}
                className="resize-handle"
                aria-label="Изменить ширину боковой панели"
              />

              {/* Центральная панель */}
              <Panel
                id="email-list"
                order={2}
                defaultSize={workspaceFocus?0:Math.min(50,Math.max(listMinSize,panelLayout?.[1] ?? 30))}
                minSize={workspaceFocus?0:listMinSize}
                collapsible
                collapsedSize={0}
                maxSize={workspaceFocus?0:50}
              >
                <div className="flex h-full flex-col"><div className="min-h-0 flex-1">
                <EmailList
                  emails={visibleEmails}
                  pagination={pageEnabled?{hasMore:pages.hasMore,loading:pages.loading,error:pages.error,loadMore:pages.loadMore}:undefined}
                  folders={remoteFolders}
                  onMove={handleMove}
                  folder={folder}
                  selectedId={selectedId}
                  outsidePageId={pageEnabled&&!filtersActive&&selectedId!==null&&!pageLocations.has(selectedId)?selectedId:null}
                  revealKey={mailRevealKey}
                  search={search}
                  onSearch={setSearch}
                  onSelect={handleSelect}
                  onStar={handleStar} onUnread={handleUnread}
                  filters={filters}
                  onFiltersChange={handleFiltersChange}
                  labels={orderedLabels}
                  mailLabels={mailLabels}
                  mailManagers={mailManagers}
                  controlMarkers={controlMarkers}
                  onOpenControlCase={openControl}
                  managerColors={managerColors}
                  onToggleLabel={handleToggleLabel}
                  accounts={savedAccounts.map(a=>({login:a.login,key:JSON.stringify([a.host,a.port,a.login])}))}
                  searchNotice={searchNotice}
                  onOpenAiSearch={()=>setAiSearchOpen(true)}
                  crmHits={filtersActive?crmHits:undefined}
                  documentSources={filtersActive?searchSources:undefined}
                  onOpenCrm={openCrm}
                  onCrmContact={email=>{setSearch(email);setCrmOpen(false);}}
                  activeLabel={activeLabel}
                  onClearLabel={()=>selectLabel(null)}
                  selectedIds={selectedIds}
                  onCheck={handleCheck}
                  onOpenRules={()=>openSettings("rules")}
                  onUrgent={handleUrgent}
                  searchHistory={searchHistory}
                  onSearchSubmit={recordSearchHistory}
                  onHistorySelect={q=>{setSearch(q);recordSearchHistory(q);}}
                  onHistoryRemove={removeHistoryItem}
                  onHistoryClear={clearSearchHistory}
                  freshIds={freshIds}
                  onHighlightEnd={clearFreshOne}
                />
                </div></div>
              </Panel>

              <PanelResizeHandle
                disabled={workspaceFocus} className="resize-handle"
                aria-label="Изменить ширину списка писем"
              />

              {/* Правая панель */}
              <Panel
                id="email-view"
                order={3}
                defaultSize={100-sidebarDefaultSize-(workspaceFocus?0:Math.min(50,Math.max(listMinSize,panelLayout?.[1] ?? 30)))}
                minSize={workspaceFocus?viewMinSize:contactOpen?Math.min(100-sidebarMinSize-listMinSize,(300+contactWidth+6)/containerWidth*100):viewMinSize}
              >
                <div className="flex h-full min-w-0"><div className="flex min-w-0 flex-1 flex-col">{!selectedEmail&&<div className="flex h-11 shrink-0 items-center justify-end gap-2 border-b border-[var(--border)] px-2"><button type="button" className="rounded px-2 py-1 text-xs text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>setJournalOpen(true)}>Журнал отправки</button>{contactOpen&&<button type="button" className="rounded px-2 py-1 text-xs text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>toggleContact(false)}>Скрыть клиента</button>}</div>}<div className="min-h-0 flex-1">
                <EmailView
                  aiEnabled={aiEnabled}
                  focusAttachmentId={controlFocusAttachment}
                  onFocusAttachmentHandled={()=>setControlFocusAttachment(null)}
                  onContact={openContact}
                  workspaceActions={<>{returnOrigin&&originMatches(returnOrigin,selectedEmail)&&<button type="button" title="Вернуться к источнику" className="ui-button" onClick={()=>{const origin=returnOrigin.workspace;setReturnOrigin(null);setControlFocusAttachment(null);setCrmOpen(origin==="crm");setControlOpen(origin==="control");setAnalyticsOpen(origin==="analytics");setAiSearchOpen(origin==="search");}}>← {SOURCE_LABEL[returnOrigin.workspace]}</button>}<button type="button" title="Журнал отправки" aria-label="Журнал отправки" className="rounded p-1.5 text-[11px] text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>setJournalOpen(true)}>Журнал</button><button type="button" title={readingFocus?"Вернуть панели":"Развернуть письмо"} aria-pressed={readingFocus} onClick={()=>setReadingFocus(v=>!v)} className="rounded p-1.5 text-[11px] text-[var(--muted)] hover:bg-[var(--hover)]">{readingFocus?"Панели":"Фокус"}</button><button type="button" title={contactOpen?"Скрыть клиента":"Показать клиента"} aria-label={contactOpen?"Скрыть клиента":"Показать клиента"} aria-pressed={contactOpen} onClick={()=>toggleContact(!contactOpen)} className={`rounded p-1.5 hover:bg-[var(--hover)] ${contactOpen?"bg-[var(--selected)] text-[var(--text)]":"text-[var(--muted)]"}`}><PanelRight size={17}/></button></>}
                  mode={mailView} onMode={mode=>{setConversationChoice(null);setMailView(mode);}} allEmails={emails} resolvedThread={threadEmails} onLoad={loadMail}
                  conversationScope={conversationScope} onConversationScope={changeConversationScope} historyEmails={historyEmails} historyTitle={conversationScope==="organization"?(conversationOrg?.shortName||conversationOrg?.name||"Организация"):(conversationCard?.contact?.name||conversationAddress)} historyLoading={conversationScope!=="dialog"&&(!conversationError&&(!lookup||historyPages.loading))} historyError={conversationError||historyPages.error||""} historyHasMore={historyReady&&historyPages.hasMore} onHistoryMore={()=>void historyPages.loadMore()} ownAddresses={ownAddresses}
                  email={selectedEmail}
                  folders={remoteFolders}
                  isSpam={!!selectedEmail && (folder==="spam" || remoteFolders.some(f=>f.account===selectedEmail.account && f.name===selectedEmail.localFolder && f.attributes.some(a=>a.toLowerCase().replace(/^\\\\/,"")==="junk")))}
                  onExportRemote={handleExportRemote}
                  onClose={closeMailPane}
                  onStar={handleStar} onUnread={handleUnread} onRead={handleRead} onUrgent={handleUrgent}
                  onMove={handleMove}
                  onReply={handleReply}
                  labels={orderedLabels}
                  mailLabels={selectedMailLabels}
                  allMailLabels={mailLabels}
                  mailManagers={mailManagers}
                  managerColors={managerColors}
                  onToggleLabel={handleToggleLabel}
                  onOpenRules={openRulesSettings}
                />
                </div>
                {selectedEmail&&<div className={`shrink-0 border-t border-[var(--border)] bg-[var(--surface)] ${inlineDraft?"max-h-[38%] overflow-y-auto p-2":"px-2 py-1"}`}>
                  {inlineStatusFor(selectedEmail.id)&&<div className="mb-2 text-xs" role="status">{inlineStatusFor(selectedEmail.id)==="synced"?"Отправлено · копия синхронизирована":["accepted","append_pending"].includes(inlineStatusFor(selectedEmail.id))?"Отправлено (SMTP принято) · копия ожидает IMAP":inlineStatusFor(selectedEmail.id)==="queued"?"В очереди отправки":inlineStatusFor(selectedEmail.id)==="sending"?"Отправляется":inlineStatusFor(selectedEmail.id)==="failed"?"SMTP отклонил письмо. См. журнал отправки.":"Результат отправки не подтверждён. Не отправляйте повторно."}{inlineStatusFor(selectedEmail.id)!=="synced"&&<button className="ml-2 underline" disabled={inlineCopyBusy!==null} onClick={()=>void checkInline(selectedEmail)}>{inlineCopyBusy?"Проверяется…":"Проверить статус"}</button>}{inlineStatusFor(selectedEmail.id)==="accepted"&&<button type="button" className="ml-2 rounded border border-[var(--border)] px-2 py-1 text-[var(--accent)] disabled:opacity-50" disabled={inlineCopyBusy!==null} onClick={()=>void checkInline(selectedEmail,true)}>Сохранить копию на сервере</button>}{(inlineError||inlineOperationError(selectedEmail.id))&&<p className="mt-1 text-[var(--muted)]">{inlineError||inlineOperationError(selectedEmail.id)}</p>}</div>}
                  {!inlineDraft?<div className="flex items-center gap-2"><button type="button" className="rounded px-2 py-1 text-xs hover:bg-[var(--hover)]" disabled={mailTaskLoading} onClick={()=>void createMailTask(selectedEmail)}>{mailTaskLoading?"Подготовка…":"+ Задача"}</button><button className="rounded border border-[var(--border)] px-2.5 py-1 text-xs text-[var(--text)] hover:bg-[var(--hover)]" onClick={()=>handleReply(selectedEmail,"reply")}>Ответить</button></div>:<InlineReply
                    draft={inlineDraft}
                    accounts={panelAccounts}
                    account={inlineAccount}
                    signatures={inlineSignatures}
                    templates={templates}
                    disabled={inlineSaving||!!inlineOperations[selectedEmail.id]}
                    saving={inlineSaving}
                    status={inlineSaveStatus}
                    error={inlineError}
                    onUpdate={(key,value)=>updateInline(key,value)}
                    onUpdateBody={updateInlineBody}
                    onSend={()=>void sendInline(selectedEmail,inlineDraft)}
                    onSave={()=>void saveInline(selectedEmail.id,inlineDraft)}
                    onClose={()=>void transferInline(selectedEmail,inlineDraft,false)}
                    onExpand={()=>void transferInline(selectedEmail,inlineDraft,true)}
                    onAccountChange={value=>changeInlineAccount(selectedEmail.id,value)}
                    onSignatureChange={value=>changeInlineSignature(selectedEmail.id,value)}
                    onTemplate={(template,html,text,subject)=>void insertInlineTemplate(selectedEmail.id,template,html,text,subject)}
                    onManageTemplates={()=>openSettings("templates")}
                    aiEnabled={aiEnabled}
                    aiBusy={aiBusy}
                    onAiDraft={()=>void insertInlineAiDraft(selectedEmail)}
                    onAiEdit={instruction=>void editInlineAiDraft(selectedEmail,instruction)}
                    onAddFiles={files=>void addInlineFiles(selectedEmail.id,files)}
                    onRemoveAttachment={index=>removeInlineAttachment(selectedEmail.id,index)}
                  />}
                </div>}
                </div>{contactOpen&&<><div role="separator" aria-label="Ширина карточки клиента" aria-orientation="vertical" aria-valuemin={220} aria-valuemax={440} aria-valuenow={contactWidth} tabIndex={0} className="w-1 shrink-0 cursor-col-resize touch-none bg-[var(--border)] hover:bg-[var(--accent)]" onKeyDown={e=>{if(e.key==="ArrowLeft"||e.key==="ArrowRight"){e.preventDefault();saveContactWidth(Math.max(220,Math.min(440,contactWidth+(e.key==="ArrowLeft"?10:-10))));}}} onPointerDown={e=>{if(e.button!==0)return;e.preventDefault();e.currentTarget.setPointerCapture(e.pointerId);e.currentTarget.dataset.startX=String(e.clientX);e.currentTarget.dataset.startWidth=String(contactWidth);}} onPointerMove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))setContactWidth(Math.max(220,Math.min(440,Number(e.currentTarget.dataset.startWidth)+Number(e.currentTarget.dataset.startX)-e.clientX)));}} onPointerCancel={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))e.currentTarget.releasePointerCapture(e.pointerId);}} onPointerUp={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId)){e.currentTarget.releasePointerCapture(e.pointerId);saveContactWidth(Math.max(220,Math.min(440,Number(e.currentTarget.dataset.startWidth)+Number(e.currentTarget.dataset.startX)-e.clientX)));}}}/><div className="h-full shrink-0" style={{width:contactFocus?contactTargetWidth:contactWidth,maxWidth:contactFocus?"55%":"45%"}}><ContactPanel onExportRemote={handleExportRemote} onOpenConversation={address=>openConversation("contact",address)} onOpenMail={openAiSearchEmail} onPrepareDocuments={prepareClientDocuments} pinned={contactPinned} onTogglePin={toggleContactPin} onRequestCard={requestContactCard} email={selectedEmail} emails={emails} ownAddresses={ownAddresses} accounts={panelAccounts} convert={convertContactHeader} onClose={closeContact} onSelect={email=>{setConversationChoice(null);setMailView("mail");handleContactSelect(email);}} onOpenCrm={openCrm}/></div></>}</div>
              </Panel>
            </PanelGroup>
          ) : (
            <div className="flex h-full items-center justify-center">
              <button onClick={()=>setSettingsOpen(true)} className="rounded bg-[var(--accent)] px-5 py-3 text-[var(--on-accent)]">Настроить почту</button>
            </div>
          )}
        </div>
      </div>

      {taskNotice>0&&!composeOpen&&!settingsOpen&&!connectOpen&&<aside role="status" className="fixed bottom-4 right-4 z-40 flex max-w-sm items-center gap-3 rounded-xl border border-[var(--border)] bg-[var(--surface)] p-3 text-xs shadow-lg">
        <div className="min-w-0"><strong className="block text-sm">Наступил срок напоминания</strong><span className="text-[var(--muted)]">Ожидают внимания: {taskNotice}</span></div>
        <button type="button" className="rounded border border-[var(--border)] px-2 py-1 hover:bg-[var(--hover)]" onClick={()=>{setTaskNotice(0);openTaskList("reminders");}}>Открыть</button>
        <button type="button" aria-label="Скрыть уведомление" className="rounded px-2 py-1 text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>setTaskNotice(0)}>×</button>
      </aside>}
      {journalOpen&&<OutgoingJournal onClose={()=>setJournalOpen(false)}/>}
      <AiSearchPanel open={aiSearchOpen} accounts={panelAccounts} onClose={()=>setAiSearchOpen(false)} onOpenEmail={openAiSearchEmail} onOpenCrm={target=>{setAiSearchOpen(false);openCrm(target);}} onOpenDocument={(login,header,id)=>openAiSearchEmail(login,header,id)}/>
      <SettingsModal theme={theme} onThemeSaved={setTheme} syncProgress={syncProgress} defaultView={defaultView} onDefaultViewSaved={setDefaultView} workspaceWidth={contactWidth} workspacePinned={contactPinned} onWorkspaceSettings={applyWorkspaceSettings} onWorkspaceReset={resetPanelLayout} onProcessingSaved={setProcessingFolders} folders={remoteFolders} open={settingsOpen&&!connectOpen} accounts={savedAccounts} active={accounts.map(a=>a.login)} onClose={()=>setSettingsOpen(false)} onAdd={()=>editAccount()} onEdit={editAccount} onRemove={removeAccount} initialTab={settingsTab} labels={labels} onCreateLabel={createLabel} onUpdateLabel={updateLabel} onDeleteLabel={deleteLabel} onTemplatesChanged={()=>void loadTemplates()} onRulesChanged={()=>{void loadLabels();setLabelsVersion(v=>v+1);setFolderRefresh(v=>v+1);}} selectedIds={selectedIds} mailStatus={mailStatus} onOpenJournal={()=>setJournalOpen(true)}/>
      <ConnectModal
        open={connectOpen}
        connected={true}
        remember={remember}
        initialConfig={config}
        onClose={() => setConnectOpen(false)}
        onConnected={handleConnected}
      />

      {mailTaskSeed&&<TaskModal seed={mailTaskSeed} onClose={()=>setMailTaskSeed(null)} onSaved={()=>{setMailTaskSeed(null);setMailTaskNotice("Задача создана");}}/>}
      {mailTaskNotice&&<div role="status" className="fixed bottom-4 right-4 z-40 flex items-center gap-3 rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 text-xs shadow-lg"><span>{mailTaskNotice}</span><button type="button" aria-label="Закрыть сообщение" onClick={()=>setMailTaskNotice("")}>×</button></div>}
      <ComposeModal
        accounts={savedAccounts}
        open={composeOpen}
        initialDraft={initialDraft}
        onClose={() => setComposeOpen(false)}
        onSave={handleSaveDraft}
        onAccepted={draft=>{void refreshLocalSent();if(!draft.inReplyTo)return;const original=emails.find(e=>e.messageId===draft.inReplyTo&&e.remote);if(original)void markReplyAccepted(original);}}
        onSubmitted={id=>{setEmails(old=>old.filter(e=>e.localDraft?.id!==id));}}
        templates={templates}
        onManageTemplates={()=>openSettings("templates")}
        onReloadTemplates={()=>{void loadTemplates();}}
      />
    </main>
  );
}