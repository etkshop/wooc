"use client";
import OutgoingJournal from "./components/OutgoingJournal";
import { fetchFolderCounts, fetchFolderPage, fetchInboxPage } from "./mailPages";
import type { FolderCursor, InboxCursor } from "./mailPages";
import { useMailPages } from "./useMailPages";
import { useWorkspace } from "./useWorkspace";

import {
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
import type { Email } from "./components/EmailList";

import EmailView from "./components/EmailView";
import ContactPanel from "./components/ContactPanel";
import { PanelRight } from "lucide-react";

import ConnectModal from "./components/ConnectModal";
import type { ImapConfig } from "./components/ConnectModal";

import SettingsModal from "./components/SettingsModal";
import ComposeModal from "./components/ComposeModal";
import type { Draft } from "./components/ComposeModal";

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
};

type IncomingHeader={to?:string[];cc?:string[];reply_to?:string[];references?:string;message_id?:string;in_reply_to?:string;preview?:string;sender:string;address:string;subject:string;date:string;unread:boolean;starred:boolean;answered?:boolean;folder:string;uid:number;validity:number};
function fromHeader(h:IncomingHeader,login:string,id:number):Email{
 const d=new Date(h.date),valid=!Number.isNaN(d.getTime()),today=new Date(),yesterday=new Date();yesterday.setDate(today.getDate()-1);
 return {id,to:h.to,cc:h.cc,replyTo:h.reply_to,references:h.references,messageId:h.message_id,inReplyTo:h.in_reply_to,sender:h.sender,address:h.address,subject:h.subject||"Без темы",date:valid?d.toLocaleString("ru-RU"):h.date,timestamp:valid?d.getTime():undefined,group:valid&&d.toDateString()===today.toDateString()?"Сегодня":valid&&d.toDateString()===yesterday.toDateString()?"Вчера":"Ранее",avatar:h.sender.slice(0,2).toUpperCase(),color:"#4568a8",unread:h.unread,starred:h.starred,answered:h.answered,folder:h.folder.toUpperCase()==="INBOX"?"inbox":`mailbox:${JSON.stringify([login,h.folder])}`,account:login,remote:{folder:h.folder,uid:h.uid,validity:h.validity},preview:h.preview??"",body:"Откройте письмо для загрузки."};
}
export default function MailPage() {
  const containerRef = useRef<HTMLDivElement>(null);

  const [containerWidth, setContainerWidth] = useState(1920);

  const [journalOpen,setJournalOpen]=useState(false);
  const [connected, setConnected] = useState(false);
  const [connectOpen, setConnectOpen] = useState(false);
  const [initializing, setInitializing] = useState(true);

  const [config, setConfig] =
    useState<ImapConfig>(INITIAL_CONFIG);

  const [session, setSession] = useState<ImapConfig | null>(null);
  const [accounts,setAccounts] = useState<ImapConfig[]>([]);
  const [savedAccounts,setSavedAccounts] = useState<ImapConfig[]>([]);
  const [syncProgress,setSyncProgress]=useState<{account:string;folder:string;total?:number;completed?:number;status:"ready"|"syncing"|"error"}[]>([]);
  useEffect(()=>{let cancelled=false;let off:(()=>void)|undefined;void listen<{account:string;folder:string;total?:number;completed?:number;status:"ready"|"syncing"|"error"}>("mail-sync-progress",({payload})=>{if(!cancelled)setSyncProgress(old=>{const previous=old.find(x=>x.account===payload.account&&x.folder===payload.folder);return [...old.filter(x=>x.account!==payload.account||x.folder!==payload.folder),{...previous,...payload}];});}).then(fn=>{if(cancelled)fn();else off=fn;}).catch(console.error);return()=>{cancelled=true;off?.();};},[]);
  useEffect(()=>{let active=true;void invoke<{account:string;folder:string;total?:number;completed?:number;status:"ready"|"syncing"|"error"}[]>("cached_sync_progress").then(rows=>{if(active)setSyncProgress(old=>[...old,...rows.filter(r=>!old.some(x=>x.account===r.account&&x.folder===r.folder))]);}).catch(console.error);return()=>{active=false;};},[]);
  const [contactOpen,setContactOpen]=useState(false);
  const [contactPinned,setContactPinned]=useState(false);
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"contact-panel-pinned"}).then(v=>{if(active)setContactPinned(v==="true");}).catch(console.error);return()=>{active=false;};},[]);
  const toggleContactPin=()=>{const next=!contactPinned;setContactPinned(next);void invoke("save_setting",{key:"contact-panel-pinned",payload:String(next)}).catch(console.error);};
  const [contactWidth,setContactWidth]=useState(380);
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"contact-panel-width"}).then(v=>{const n=Number(v);if(active&&n>=220&&n<=440)setContactWidth(n);}).catch(console.error);return()=>{active=false;};},[]);
  const saveContactWidth=(n:number)=>{setContactWidth(n);void invoke("save_setting",{key:"contact-panel-width",payload:String(n)}).catch(console.error);};
  useEffect(()=>{let active=true;void invoke<string|null>("load_setting",{key:"contact-panel-open"}).then(v=>{if(active)setContactOpen(v==="true");}).catch(console.error);return()=>{active=false;};},[]);
  const toggleContact=(open:boolean)=>{setContactOpen(open);void invoke("save_setting",{key:"contact-panel-open",payload:String(open)}).catch(console.error);};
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
  const [editing,setEditing] = useState<string|null>(null);
  const [remember,setRemember] = useState(false);
  const [collapsed,setCollapsed] = useState(false);
  const nextId = useRef(0);
  const [panelLayout,setPanelLayout]=useState<number[]|undefined>();
  const [historyDays, setHistoryDays] = useState(7);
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
  const localSentIds=useRef(new Map<string,number>());
  const refreshLocalSent=useCallback(async()=>{
    try{
      const rows=await invoke<{id:string;login:string;date:number;status:string;messageId:string;inReplyTo:string;references:string;subject:string;recipient:string;body:string}[]>("local_sent_messages");
      const copies:Email[]=rows.map(row=>{
        let id=localSentIds.current.get(row.id);
        if(id===undefined){id=--nextId.current;localSentIds.current.set(row.id,id);}
        return {id,account:row.login,folder:"local-sent",sender:row.login,address:row.login,to:[row.recipient],subject:row.status==="sending"?"[Отправляется] "+row.subject:row.status==="uncertain"?"[Отправка не подтверждена] "+row.subject:row.subject,date:new Date(row.date*1000).toLocaleString("ru-RU"),timestamp:row.date*1000,group:"Ранее",avatar:row.login.slice(0,2).toUpperCase(),color:"#4568a8",unread:false,starred:false,messageId:row.messageId,inReplyTo:row.inReplyTo,references:row.references,preview:row.body.slice(0,160),body:row.body};
      });
      setEmails(old=>[...old.filter(e=>e.folder!=="local-sent"),...copies.filter(c=>!old.some(e=>e.remote&&e.account===c.account&&e.messageId===c.messageId))]);
    }catch(error){console.error("Local sent copies",error);}
  },[]);
  useEffect(()=>{let disposed=false;let stop:(()=>void)|undefined;void listen("outgoing-operation-changed",()=>{if(!disposed)void refreshLocalSent();}).then(unlisten=>{if(disposed)unlisten();else{stop=unlisten;void refreshLocalSent();}}).catch(console.error);void refreshLocalSent();const timer=window.setInterval(()=>void refreshLocalSent(),5000);return ()=>{disposed=true;stop?.();window.clearInterval(timer);};},[refreshLocalSent]);


  const [selectedId, setSelectedId] =
    useState<number | null>(null);

  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");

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
        const drafts=await invoke<{id:string;updated_at:number;account_key:string|null;draft:{to:string[];cc:string[];bcc:string[];subject:string;body:string;in_reply_to?:string;references?:string;attachments?:Draft['attachments']};operation_id:string|null}[]>("list_outgoing_drafts");
        if(!cancelled)setEmails(old=>[...old.filter(e=>!e.localDraft),...drafts.filter(d=>!d.operation_id).map((d):Email=>({id:--nextId.current,localDraft:{id:d.id,accountKey:d.account_key??undefined,to:d.draft.to.join(", "),cc:d.draft.cc.join(", "),bcc:d.draft.bcc.join(", "),subject:d.draft.subject,body:d.draft.body,inReplyTo:d.draft.in_reply_to,references:d.draft.references,attachments:d.draft.attachments},timestamp:d.updated_at*1000,sender:d.draft.to.join(", ")||"Без получателя",address:d.draft.to.join(", "),subject:d.draft.subject||"Без темы",preview:d.draft.body.slice(0,160),body:d.draft.body,date:new Date(d.updated_at*1000).toLocaleString("ru-RU"),group:"Ранее",avatar:"Ч",color:"#57677e",unread:false,starred:false,folder:"drafts"}))]);
        setInitializing(false);
        const results=await Promise.all(saved.filter(a=>a.password).map(async a=>{
          try{const r=await invoke<unknown>("test_imap_connection",{...a});return r===false||(typeof r==="object"&&r!==null&&"success" in r&&r.success===false)?null:a;}catch{return null;}
        }));
        if(cancelled)return;
        const live=results.filter((a):a is ImapConfig=>a!==null);
        setAccounts(live);setSession(live[0]??saved[0]??null);setConnected(saved.length>0);setFolder("all-inbox");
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
  const [liveLocations,setLiveLocations]=useState<Set<string>>(()=>new Set());
  useEffect(()=>{
    let cancelled=false;
    let unsubscribe:(()=>void)|undefined;
    const pending=new Map<string,{email:Email;token:string}>();
    let timer:number|undefined;
    const locationKey=(e:Email)=>JSON.stringify([e.account,e.remote?.folder,e.remote?.validity,e.remote?.uid]);
    function flush(){
      timer=undefined;
      if(cancelled)return;
      const active=new Set(Array.from(syncJobs.current.values(),j=>j.token));
      const batch=new Map(Array.from(pending).filter(([,v])=>active.has(v.token)));
      pending.clear();
      if(!batch.size)return;
      setLiveLocations(old=>{const next=new Set(old);for(const key of batch.keys())next.add(key);while(next.size>200){const first=next.values().next().value;if(first===undefined)break;next.delete(first);}return next;});
      setEmails(old=>{
        const remaining=new Map(batch);
        const updated=old.map(e=>{
          if(!e.remote)return e;
          const key=locationKey(e), entry=remaining.get(key);
          if(!entry)return e;
          remaining.delete(key);
          const email=entry.email;
          return {...e,folder:email.folder,unread:email.unread,starred:email.starred,answered:email.answered,preview:email.preview||e.preview,to:email.to??e.to,cc:email.cc??e.cc,replyTo:email.replyTo??e.replyTo,references:email.references||e.references,messageId:email.messageId||e.messageId,inReplyTo:email.inReplyTo||e.inReplyTo};
        });
        // Events are emitted after SQLite commits; display the committed header immediately.
        return [...updated,...Array.from(remaining.values(),entry=>entry.email)];
      });
    }
    async function subscribe(){
      const off=await listen<{to?:string[];cc?:string[];reply_to?:string[];references?:string;message_id?:string;in_reply_to?:string;preview?:string;account:string;key:string;sender:string;address:string;subject:string;date:string;unread:boolean;starred:boolean;answered?:boolean;folder:string;uid:number;validity:number}>("new-email",({payload})=>{
        const job=Array.from(syncJobs.current.values()).find(j=>j.token===payload.account);
        if(cancelled||!job)return;
        const id=--nextId.current;
        const date=new Date(payload.date), valid=!Number.isNaN(date.getTime()), today=new Date(), yesterday=new Date();yesterday.setDate(today.getDate()-1);
        const group=valid&&date.toDateString()===today.toDateString()?"Сегодня":valid&&date.toDateString()===yesterday.toDateString()?"Вчера":"Ранее";
        const email:Email={id,to:payload.to,cc:payload.cc,replyTo:payload.reply_to,references:payload.references,messageId:payload.message_id,inReplyTo:payload.in_reply_to,sender:payload.sender,address:payload.address,subject:payload.subject||"Без темы",date:valid?date.toLocaleString("ru-RU"):payload.date,group,timestamp:valid?date.getTime():0,avatar:payload.sender.slice(0,2).toUpperCase(),color:"#4568a8",unread:payload.unread,starred:payload.starred,answered:payload.answered,folder:payload.folder.toUpperCase()==="INBOX"?"inbox":`mailbox:${JSON.stringify([job.config.login,payload.folder])}`,account:job.config.login,remote:{folder:payload.folder,uid:payload.uid,validity:payload.validity},preview:payload.preview??"",body:"Откройте письмо для загрузки."};
        pending.set(locationKey(email),{email,token:payload.account});
        if(timer===undefined)timer=window.setTimeout(flush,0);
      });

      if(cancelled){off();return;}
      unsubscribe=off;
      setSyncListenerReady(true);
    }
    void subscribe().catch(console.error);
    return ()=>{
      cancelled=true;
      unsubscribe?.();
      if(timer!==undefined)window.clearTimeout(timer);
      pending.clear();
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
  const contactFocus=contactOpen && (!contactPinned && containerWidth < 1500 || containerWidth < 1100);
  const workspaceFocus=contactFocus||readingFocus;
  const contactTargetWidth=Math.min(contactWidth,Math.floor((containerWidth-64)*0.55));
  const {groupRef,onLayout:handleWorkspaceLayout}=useWorkspace(containerWidth,workspaceFocus,connected&&!initializing,sizes=>{void invoke("save_setting",{key:"panel-layout",payload:JSON.stringify(sizes)}).catch(console.error);},panelLayout);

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
    const timer=window.setTimeout(()=>{
      void invoke("prioritize_mail_folder",{...job.config,folder:name,token:job.token}).catch(console.error);
    },350);
    return ()=>{window.clearTimeout(timer);void invoke("clear_priority_mail_folder").catch(console.error);};
  },[priorityKey,connected,syncListenerReady,accounts,remoteFolders]);
  const searchQuery=debouncedSearch.trim();
  const pageEnabled=!!searchQuery||!!pageTarget&&!search.trim();
  const pageKey=JSON.stringify([pageEnabled,searchQuery,folder,savedAccounts.map(a=>[a.host,a.port,a.login]),session?.login]);
  const pages=useMailPages<PageEntry,PageCursor>(pageKey,async cursor=>{
    if(searchQuery)return invoke<import("./mailPages").Page<PageEntry,InboxCursor>>("search_cache_page",{accounts:savedAccounts.map(({host,port,login})=>({host,port,login})),query:searchQuery,cursor,limit:100});
    if(!pageEnabled||!pageTarget)return {items:[],next_cursor:null};
    if(pageTarget.kind==="all")return fetchInboxPage<IncomingHeader>(savedAccounts,cursor as InboxCursor|null);
    const result=await fetchFolderPage<IncomingHeader>(pageTarget.owner,pageTarget.name,cursor as FolderCursor|null);
    return {items:result.items.map(header=>({login:pageTarget.owner.login,header})),next_cursor:result.next_cursor};
  },item=>JSON.stringify([item.login,item.header.folder,item.header.validity,item.header.uid]));
  useEffect(()=>{
    if(!pageEnabled||!pages.items.length)return;
    const candidates=pages.items.map(({login,header})=>fromHeader(header,login,--nextId.current));
    setEmails(old=>{
      const keys=new Set(old.filter(e=>e.remote).map(e=>JSON.stringify([e.account,e.remote!.folder,e.remote!.validity,e.remote!.uid])));
      const additions=candidates.filter(e=>{const key=JSON.stringify([e.account,e.remote!.folder,e.remote!.validity,e.remote!.uid]);if(keys.has(key))return false;keys.add(key);return true;});
      return additions.length?[...old,...additions]:old;
    });
  },[pageEnabled,pages.items]);
  useEffect(()=>{
    let disposed=false;
    let unsubscribe:(()=>void)|undefined;
    void listen<{account:string;folder:string;validity:number;uid:number;starred:boolean;answered?:boolean;unread:boolean}>("mail-flags",({payload})=>{
      const job=Array.from(syncJobs.current.values()).find(j=>j.token===payload.account);
      if(disposed||!job)return;
      setEmails(old=>{
        let changed=false;
        const next=old.map(e=>{
          if(e.account!==job.config.login||e.remote?.folder!==payload.folder||e.remote.validity!==payload.validity||e.remote.uid!==payload.uid)return e;
          if(e.starred===payload.starred&&e.unread===payload.unread&&Boolean(e.answered)===Boolean(payload.answered))return e;
          changed=true;
          return {...e,starred:payload.starred,answered:payload.answered,unread:payload.unread};
        });
        return changed?next:old;
      });
    }).then(off=>{if(disposed)off();else unsubscribe=off;}).catch(console.error);
    return ()=>{disposed=true;unsubscribe?.();};
  },[]);
  // Hide disappeared locations immediately, even while a page refresh is pending.
  const [missingLocations,setMissingLocations]=useState<Set<string>>(()=>new Set());
  useEffect(()=>{
    let disposed=false;let unsubscribe:(()=>void)|undefined;
    void listen<{account:string;folder:string;validity:number;changes:{uid:number;present:boolean}[]}>("mail-locations-changed",({payload})=>{
      const job=Array.from(syncJobs.current.values()).find(j=>j.token===payload.account);
      if(disposed||!job)return;
      setMissingLocations(old=>{
        const next=new Set(old);
        for(const change of payload.changes){
          const key=JSON.stringify([job.config.login,payload.folder,payload.validity,change.uid]);
          if(change.present)next.delete(key);else next.add(key);
        }
        return next;
      });
    }).then(off=>{if(disposed)off();else unsubscribe=off;}).catch(console.error);
    return()=>{disposed=true;unsubscribe?.();};
  },[]);
  const refreshPages=pages.refresh;
  useEffect(()=>{
    if(!pageEnabled)return;
    let timer:number|undefined;
    let disposed=false;
    const unlisteners:(()=>void)[]=[];
    const schedule=({payload}:{payload:{account:string;folder:string}},urgent=false)=>{
      const job=Array.from(syncJobs.current.values()).find(j=>j.token===payload.account);
      if(!job||(!pageTarget&&!searchQuery))return;
      if(searchQuery&&!urgent)return;
      if(!searchQuery&&pageTarget&&(pageTarget.kind==="all" ? payload.folder.toUpperCase()!=="INBOX" : job.config.login!==pageTarget.owner.login||payload.folder!==pageTarget.name))return;
      if(disposed)return;
      if(timer!==undefined){if(!urgent)return;window.clearTimeout(timer);}
      // Coalesce bursts without holding newly indexed mail for ten seconds.
      timer=window.setTimeout(()=>{timer=undefined;void refreshPages();},0);
    };
    void listen<{account:string;folder:string}>("new-email",event=>schedule(event)).then(off=>{if(disposed)off();else unlisteners.push(off);}).catch(console.error);
    void listen<{account:string;folder:string}>("mail-locations-changed",event=>schedule(event,true)).then(off=>{if(disposed)off();else unlisteners.push(off);}).catch(console.error);
    return()=>{disposed=true;if(timer!==undefined)window.clearTimeout(timer);unlisteners.forEach(off=>off());};
  },[pageEnabled,pageKey,refreshPages,pageTarget,searchQuery]);
  const [optimisticMoves,setOptimisticMoves]=useState<Record<number,{email:Email;target:string;confirmed:boolean}>>({});
  const moveKey=(email:Email)=>JSON.stringify([email.account,email.remote?.folder,email.remote?.validity,email.remote?.uid]);
  useEffect(()=>{
    let disposed=false, revision=0;
    let off:(()=>void)|undefined;
    const refresh=async()=>{
      const current=++revision;
      try{
        const rows=await invoke<{email:Email;target:string;confirmed:boolean}[]>("local_mail_moves");
        if(disposed||current!==revision)return;
        setOptimisticMoves(old=>{
          const next:typeof old={};
          const previous=new Map(Object.values(old).map(m=>[moveKey(m.email),m]));
          for(const row of rows){
            const existing=previous.get(moveKey(row.email));
            const id=existing?.email.id??--nextId.current;
            next[id]={...row,email:{...row.email,id}};
          }
          return next;
        });
      }catch(error){console.error("Local move projection refresh failed",error);}
    };
    void listen("local-mail-moves-changed",()=>{void refresh();}).then(unlisten=>{
      if(disposed){unlisten();return;}
      off=unlisten;void refresh();
    }).catch(console.error);
    return()=>{disposed=true;off?.();};
  },[]);

  const pageLocations=useMemo(()=>new Set(pages.items.map(({login,header})=>JSON.stringify([login,header.folder,header.validity,header.uid]))),[pages.items]);
  useEffect(()=>{setLiveLocations(old=>{const next=new Set(old);for(const key of pageLocations)next.delete(key);return next.size===old.size?old:next;});},[pageLocations]);
  const filteredEmails = useMemo(() => {
    const query = debouncedSearch.trim().toLowerCase();

    return emails
      .filter((email) => !!query || (folder === "all-inbox" ? email.folder === "inbox" : folder.startsWith("account:") ? email.folder === "inbox" && email.account === folder.slice(8) : folder.startsWith("mailbox:") ? (()=>{const [login,name]=JSON.parse(folder.slice(8)) as [string,string];return email.account===login && (name.toUpperCase()==="INBOX"?email.folder==="inbox":(email.remote?.folder===name||(email.folder==="local-sent"&&(/^(sent|sent items|sent messages|inbox[./]sent)$/i.test(name)||remoteFolders.some(f=>f.account===login&&f.name===name&&f.attributes.some(a=>/sent/i.test(a)))))));})() : email.folder === folder && (folder !== "inbox" || email.account === session?.login)))
      .filter((email) => {
        if (!query) return true;
        if(email.remote)return pageLocations.has(JSON.stringify([email.account,email.remote.folder,email.remote.validity,email.remote.uid]));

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
      .sort((a, b) => {

        const timestamp=(e:Email)=>e.timestamp ?? (!e.remote && e.id>0 ? e.id : 0);
        return timestamp(b)-timestamp(a) || (b.remote?.uid ?? 0)-(a.remote?.uid ?? 0);
      });
  }, [emails, folder, debouncedSearch, session, pageLocations,remoteFolders]);

  const visibleEmails=filteredEmails.filter(e=>{if(e.remote&&Object.values(optimisticMoves).some(m=>moveKey(m.email)===moveKey(e)))return false;if(!e.remote)return true;const key=JSON.stringify([e.account,e.remote.folder,e.remote.validity,e.remote.uid]);return !missingLocations.has(key)&&(!pageEnabled||!!pages.error||pageLocations.has(key)||(!searchQuery&&liveLocations.has(key)));});

  // Match only a destination actually visible in the current SQLite page.
  const destinationVisible=(m:{email:Email;target:string})=>!!m.email.messageId&&visibleEmails.some(e=>e.account===m.email.account&&e.remote?.folder===m.target&&e.messageId===m.email.messageId);
  const movePreviews=Object.values(optimisticMoves).filter(m=>{
    const {email,target}=m;
    const destination=`mailbox:${JSON.stringify([email.account,target])}`;
    const inbox=target.toUpperCase()==="INBOX";
    const matches=folder===destination||(inbox&&(folder==="all-inbox"||folder===`account:${email.account}`||(folder==="inbox"&&session?.login===email.account)))||(pageTarget?.kind==="folder"&&pageTarget.owner.login===email.account&&pageTarget.name===target);
    return !searchQuery&&matches&&!destinationVisible(m);
  }).map(({email,target})=>({...email,folder:target.toUpperCase()==="INBOX"?"inbox" as const:`mailbox:${JSON.stringify([email.account,target])}` as Folder,remote:undefined,subject:email.subject+" · Перемещение"}));
  const selectedEmail =
    emails.find((email) => email.id === selectedId) ?? null;

  const [threadResult,setThreadResult]=useState<{seed:number;keys:Set<string>}|null>(null);
  const threadFolder=selectedEmail?.remote?.folder;
  const threadUid=selectedEmail?.remote?.uid;
  const threadValidity=selectedEmail?.remote?.validity;
  const threadAccount=selectedEmail?.account;
  useEffect(()=>{
    setThreadResult(null);
    if(mailView!=="dialog"||selectedId==null||threadFolder===undefined||threadUid===undefined||threadValidity===undefined)return;
    const owner=savedAccounts.find(a=>a.login===threadAccount);
    if(!owner)return;
    let cancelled=false;
    const refresh=()=>void invoke<IncomingHeader[]>("cached_mail_thread",{host:owner.host,port:owner.port,login:owner.login,folder:threadFolder,uid:threadUid,validity:threadValidity}).then(headers=>{
      if(cancelled)return;
      const keys=new Set(headers.map(h=>JSON.stringify([h.folder,h.validity,h.uid])));
      const candidates=headers.map(h=>fromHeader(h,owner.login,--nextId.current));
      setEmails(previous=>{
        const locations=new Set(previous.filter(e=>e.account===owner.login&&e.remote).map(e=>JSON.stringify([e.remote!.folder,e.remote!.validity,e.remote!.uid])));
        const missing=candidates.filter(e=>{const key=JSON.stringify([e.remote!.folder,e.remote!.validity,e.remote!.uid]);if(locations.has(key))return false;locations.add(key);return true;});
        const previews=new Map(headers.map(h=>[JSON.stringify([h.folder,h.validity,h.uid]),h.preview??""]));
        return [...previous.map(e=>{
          if(e.account!==owner.login||!e.remote)return e;
          const preview=previews.get(JSON.stringify([e.remote.folder,e.remote.validity,e.remote.uid]));
          return preview===undefined||preview===e.preview?e:{...e,preview};
        }),...missing];
      });
      setThreadResult({seed:selectedId,keys});
    }).catch(()=>{if(!cancelled)setThreadResult(null);});
    refresh();
    const timer=window.setInterval(refresh,5000);
    return ()=>{cancelled=true;window.clearInterval(timer);};
  },[mailView,selectedId,threadFolder,threadUid,threadValidity,threadAccount,savedAccounts]);
  const threadEmails=threadResult?.seed===selectedId?emails.filter(e=>e.account===threadAccount&&((e.remote&&threadResult.keys.has(JSON.stringify([e.remote.folder,e.remote.validity,e.remote.uid])))||(e.folder==="local-sent"&&emails.some(m=>m.account===threadAccount&&m.remote&&threadResult.keys.has(JSON.stringify([m.remote.folder,m.remote.validity,m.remote.uid]))&&m.messageId&&m.messageId===e.inReplyTo)))):undefined;

  // SQLite owns the archive. Keep a small recent metadata cache plus active UI records.
  useEffect(()=>{
    if(!pageEnabled||pages.loading||pages.error)return;
    setEmails(old=>{
      const protectedIds=new Set<number>([...(selectedId==null?[]:[selectedId])]);
      const retained=old.filter(e=>!e.remote||protectedIds.has(e.id)||
        pageLocations.has(JSON.stringify([e.account,e.remote.folder,e.remote.validity,e.remote.uid]))||liveLocations.has(JSON.stringify([e.account,e.remote.folder,e.remote.validity,e.remote.uid]))||
        (mailView==="dialog"&&threadResult?.seed===selectedId&&e.account===threadAccount&&
          threadResult.keys.has(JSON.stringify([e.remote.folder,e.remote.validity,e.remote.uid]))));
      const ids=new Set(retained.map(e=>e.id));
      const recent=old.filter(e=>!ids.has(e.id)).slice(-200);
      const keep=new Set([...ids,...recent.map(e=>e.id)]);
      return keep.size===old.length?old:old.filter(e=>keep.has(e.id));
    });
  },[pageEnabled,pages.loading,pages.error,pageLocations,liveLocations,selectedId,mailView,threadResult,threadAccount]);

  const [cachedUnread,setCachedUnread]=useState<number|null>(null);
  const unreadSignature=useMemo(()=>JSON.stringify(emails.filter(e=>e.remote&&e.remote.folder.toUpperCase()==="INBOX").map(e=>[e.id,e.unread])),[emails]);
  const scheduleCounts=useRef<()=>void>(()=>{});
  useEffect(()=>{
    let active=true;
    let running=false;
    let dirty=false;
    let pending:number|undefined;
    const unlisteners:(()=>void)[]=[];
    setCachedUnread(null);
    const refresh=async()=>{
      if(!active)return;
      if(running){dirty=true;return;}
      running=true;
      try{
        const counts=await fetchFolderCounts(savedAccounts);
        if(active)setCachedUnread(counts.reduce((sum,account)=>sum+account.folders.reduce((n,f)=>n+(f.folder.toUpperCase()==="INBOX"?f.unread:0),0),0));
      }catch(error){
        if(active)console.error("Folder counts unavailable",error);
      }finally{
        running=false;
        if(active&&dirty){dirty=false;schedule();}
      }
    };
    const schedule=()=>{
      if(!active||pending!==undefined)return;
      pending=window.setTimeout(()=>{pending=undefined;void refresh();},5000);
    };
    scheduleCounts.current=schedule;
    void refresh();
    for(const event of ["new-email","mail-flags","imap-cache-reset","mail-locations-changed"]){
      void listen(event,schedule).then(off=>{if(active)unlisteners.push(off);else off();}).catch(console.error);
    }
    const timer=window.setInterval(()=>void refresh(),60000);
    return()=>{active=false;scheduleCounts.current=()=>{};window.clearInterval(timer);if(pending!==undefined)window.clearTimeout(pending);unlisteners.forEach(off=>off());};
  },[savedAccounts]);
  useEffect(()=>{scheduleCounts.current();},[unreadSignature]);
  const unreadCount = cachedUnread ?? emails.filter(
    (email) => email.folder === "inbox" && email.unread
  ).length;

  const manualUnread=useRef<number|null>(null);
  const readInFlight=useRef(new Map<number,Promise<unknown>>());
  const handleSelect = useCallback((email: Email) => {
    manualUnread.current=null;
    if(email.localDraft){setInitialDraft(email.localDraft);setComposeOpen(true);}
    setSelectedId(email.id);
    loadMail(email);
  }, [savedAccounts]);

  // Bound hydrated message bodies; metadata and SQLite remain authoritative.
  const hydratedOrder=useRef<number[]>([]);
  function retainHydrated(id:number){
    const order=hydratedOrder.current.filter(value=>value!==id);
    order.push(id);
    const evicted=new Set(order.splice(0,Math.max(0,order.length-100)));
    hydratedOrder.current=order;
    return evicted;
  }

  function loadMail(email:Email){
    const owner = savedAccounts.find(a=>a.login===email.account);
    if (email.remote && owner) {
      void invoke<{text: string; html: string | null}>("read_email", {...owner, ...email.remote}).then(body => {
        const evicted=retainHydrated(email.id);
        setEmails(previous => previous.map(item => item.id === email.id ? {...item, body: body.text, html: body.html, segments:undefined, preview: body.text.slice(0,160)} : evicted.has(item.id)&&item.remote ? {...item,body:"Откройте письмо для загрузки.",html:undefined,segments:undefined} : item));
        void invoke<NonNullable<Email["segments"]>>("cached_mail_segments",{host:owner.host,port:owner.port,login:owner.login,...email.remote}).then(segments=>{
          setEmails(previous=>previous.map(item=>item.id===email.id&&item.body===body.text?{...item,segments,preview:segments.filter(s=>s.kind==="body").map(s=>s.text).join(" ").replace(/\s+/g," ").trim().slice(0,160)}:item));
        }).catch(console.error);
        return invoke<NonNullable<Email["attachments"]>>("list_attachments", {host:owner.host,port:owner.port,login:owner.login,...email.remote}).then(attachments => {
          setEmails(previous => previous.map(item => item.id === email.id ? {...item, attachments, attachment:attachments.length>0, attachmentError:false} : item));
        }).catch(() => {
          setEmails(previous => previous.map(item => item.id === email.id ? {...item, attachmentError:true} : item));
        });
      }).catch(() => {
        setEmails(previous => previous.map(item => item.id === email.id ? {...item, body: "Не удалось загрузить письмо. Откройте его повторно."} : item));
      });
    }


  }

  useEffect(() => {
    if (!selectedEmail?.unread || !session || manualUnread.current===selectedEmail.id) return;
    const {id, remote} = selectedEmail;
    const owner=accounts.find(a=>a.login===selectedEmail.account);
    if(remote&&!owner)return;
    const timer = window.setTimeout(() => {
      if(manualUnread.current===id)return;
      setEmails(previous=>previous.map(e=>e.id===id?{...e,unread:false}:e));
      const mark = remote ? invoke("mark_read", {...owner, ...remote}) : Promise.resolve();
      readInFlight.current.set(id,mark);
      void mark.then(() => {if(manualUnread.current!==id)setEmails(previous => previous.map(e => e.id === id ? {...e, unread:false} : e));}).catch(console.error).finally(()=>{if(readInFlight.current.get(id)===mark)readInFlight.current.delete(id);});
    }, 0);
    return () => window.clearTimeout(timer);
  }, [selectedId, selectedEmail?.unread, session, accounts]);

  const handleUnread=async(id:number)=>{
    const email=emails.find(e=>e.id===id);
    if(!email)return;
    const owner=accounts.find(a=>a.login===email.account);
    if(email.remote&&!owner){window.alert("Подключите почтовый аккаунт");return;}
    if(selectedId===id)manualUnread.current=id;
    setEmails(old=>old.map(e=>e.id===id?{...e,unread:true}:e));
    try{
      await readInFlight.current.get(id)?.catch(()=>{});
      if(email.remote&&owner)await invoke("mark_unread",{...owner,...email.remote});
      setEmails(old=>old.map(e=>e.id===id?{...e,unread:true}:e));
    }catch(error){setEmails(old=>old.map(e=>e.id===id?{...e,unread:email.unread}:e));if(manualUnread.current===id)manualUnread.current=null;window.alert("Не удалось отметить письмо непрочитанным: "+String(error));}
  };

  const handleStar = useCallback(async (id: number) => {
    const email=emails.find(e=>e.id===id);
    if(!email)return;
    const starred=!email.starred;
    const owner=accounts.find(a=>a.login===email.account);
    if(email?.remote&&!owner){window.alert("Для изменения флага требуется подключение аккаунта");return;}
    setEmails((previous) =>
      previous.map((email) =>
        email.id === id
          ? { ...email, starred }
          : email
      )
    );
    if(email.remote&&owner){try{await invoke("mark_star",{...owner,...email.remote,starred});}catch(e){setEmails(old=>old.map(item=>item.id===id&&item.starred===starred?{...item,starred:!starred}:item));console.error(e);}}
  }, [emails,accounts]);

  const handleMove = useCallback(async (id:number,targetFolder:Folder)=>{
    const email=emails.find(e=>e.id===id);
    if(!email)return;
    if(targetFolder==="trash"){window.alert("Удаление временно отключено для защиты писем на сервере.");return;}
    if(!email.remote){window.alert("Перемещение локальных черновиков пока недоступно.");return;}
    const owner=accounts.find(a=>a.login===email.account);
    if(!owner){window.alert("Для перемещения подключите аккаунт.");return;}
    const scoped=targetFolder.startsWith("mailbox:")?JSON.parse(targetFolder.slice(8)) as [string,string]:null;
    if(scoped&&scoped[0]!==owner.login){window.alert("Перемещение между аккаунтами пока недоступно.");return;}
    const special:Record<string,string>={archive:"archive",sent:"sent",drafts:"drafts",spam:"junk"};
    const target=scoped?.[1]??(targetFolder==="inbox"?"INBOX":remoteFolders.find(f=>f.account===owner.login&&f.attributes.some(a=>a.toLowerCase().replace(/^\\\\/,"")===special[targetFolder]))?.name);
    if(!target){window.alert("Папка назначения не найдена на сервере.");return;}
    if(target===email.remote.folder)return;
    if(optimisticMoves[id])return;
    setOptimisticMoves(old=>({...old,[id]:{email,target,confirmed:false}}));
    setSelectedId(old=>old===id?null:old);
    try{
      await invoke("enqueue_mail_move",{key:moveKey(email),payload:JSON.stringify({email,target,confirmed:false}),operation:{host:owner.host,port:owner.port,login:owner.login,...email.remote,target}});
      setSelectedId(old=>old===id?null:old);
      refreshPages();
    }catch(e){setOptimisticMoves(old=>{const next={...old};delete next[id];return next;});refreshPages();window.alert("Не удалось подтвердить перемещение письма: "+String(e));}
  },[emails,accounts,remoteFolders,refreshPages,optimisticMoves]);

  function handleFolderChange(nextFolder: Folder) {
    setHistoryDays(7);
    if(nextFolder.startsWith("account:") || nextFolder.startsWith("mailbox:")) {
      const login=nextFolder.startsWith("account:")?nextFolder.slice(8):(JSON.parse(nextFolder.slice(8)) as [string,string])[0];
      const owner=savedAccounts.find(a=>a.login===login);if(owner)setSession(owner);
    }
    setFolder(nextFolder);
    setSelectedId(null);
    setSearch("");
    setDebouncedSearch("");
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
  const [inlineStatuses,setInlineStatuses]=useState<Record<number,string>>({});
  async function markReplyAccepted(email:Email){
    const owner=accounts.find(a=>a.login===email.account);
    if(!owner||!email.remote)return;
    try{
      await invoke("mark_answered",{...owner,...email.remote});
      setEmails(old=>old.map(e=>e.id===email.id?{...e,answered:true}:e));
    }catch(e){console.error("Ответ отправлен, но IMAP-флаг не установлен",e);}
  }
  async function sendInline(email:Email,draft:Draft){
    if(inlineSendLock.current||inlineOperations[email.id])return;
    const account=accounts.find(a=>JSON.stringify([a.host,a.port,a.login])===inlineAccount);
    if(!account){setInlineError("Выберите аккаунт отправителя");return;}
    if(!window.confirm("Отправить письмо получателю "+draft.to+"?"))return;
    inlineSendLock.current=true;setInlineSaving(true);setInlineError("");
    const operationId=crypto.randomUUID();
    setInlineOperations(old=>({...old,[email.id]:operationId}));
    try{
      await inlineQueue.current.catch(()=>{});
      const split=(v:string)=>v.split(/[;,]/).map(x=>x.trim()).filter(Boolean);
      const references=[email.references,email.messageId].filter(Boolean).join(" ");
      const submission=await invoke<{operation_id:string;status:string}>("send_smtp_message",{accountKey:"smtp:"+inlineAccount,operationId,draftId:draft.id,draft:{to:split(draft.to),cc:split(draft.cc),bcc:split(draft.bcc),subject:draft.subject,body:draft.body,in_reply_to:email.messageId??null,references:references||null}});
      const status=submission.status;
      setInlineOperations(old=>({...old,[email.id]:submission.operation_id}));
      setInlineStatuses(old=>({...old,[email.id]:status}));
      if(status==="accepted"||status==="synced"){void refreshLocalSent();void markReplyAccepted(email);setEmails(old=>old.filter(e=>e.localDraft?.id!==draft.id));closeInline(email.id);setInlineOperations(old=>{const next={...old};delete next[email.id];return next;});}
    }catch(e){
      try{
        const saved=await invoke<{operation_id:string;status:string}|null>("outgoing_draft_submission",{draftId:draft.id});
        if(saved){setInlineOperations(old=>({...old,[email.id]:saved.operation_id}));setInlineStatuses(old=>({...old,[email.id]:saved.status}));}
        else {setInlineOperations(old=>{const next={...old};delete next[email.id];return next;});setInlineError("Отправка не начата: "+String(e));}
      }catch{setInlineError("Статус неизвестен. Проверьте журнал отправки.");}
    }
    finally{inlineSendLock.current=false;setInlineSaving(false);}
  }
  async function checkInline(email:Email){
    const operationId=inlineOperations[email.id];if(!operationId)return;
    try{const status=await invoke<string>("reconcile_sent_message",{operationId});setInlineStatuses(old=>({...old,[email.id]:status}));if(status==="synced"||status==="accepted"){void refreshLocalSent();void markReplyAccepted(email);const draftId=inlineReplies[email.id]?.id;setEmails(old=>old.filter(e=>!draftId||e.localDraft?.id!==draftId));closeInline(email.id);setInlineOperations(old=>{const next={...old};delete next[email.id];return next;});}}
    catch(e){setInlineError(String(e));}
  }
  const handleReply = useCallback((email:Email,mode:"reply"|"all"|"forward")=>{
    const forward=mode==="forward";
    const own=new Set(accounts.map(a=>a.login.trim().toLowerCase()));
    const unique=(values:string[])=>[...new Map(values.filter(v=>v.trim()&&!own.has(v.trim().toLowerCase())).map(v=>[v.trim().toLowerCase(),v.trim()])).values()];
    const outgoing=own.has(email.address.trim().toLowerCase());
    const primary=unique(outgoing?(email.to??[]):email.replyTo?.length?email.replyTo:[email.address]);
    const copies=mode==="all"?unique([...(email.to??[]),...(email.cc??[])]).filter(v=>!primary.some(p=>p.toLowerCase()===v.toLowerCase())):[];
    const draft:Draft={id:crypto.randomUUID(),inReplyTo:forward?undefined:email.messageId,references:forward?undefined:[email.references,email.messageId].filter(Boolean).join(" "),to:forward?"":primary.join(", "),cc:forward?"":copies.join(", "),bcc:"",subject:`${forward?"Fwd:":"Re:"} ${email.subject.replace(/^(?:(?:Re|Fwd):\s*)+/i,"").trim()}`,body:""};
    if(mode==="reply"&&email.id===selectedId){
      setInlineReplies(old=>old[email.id]?old:{...old,[email.id]:draft});
      setInlineError("");
      setInlineStatuses(old=>{const next={...old};if(!inlineOperations[email.id])delete next[email.id];return next;});
    }else{
      setInitialDraft({...draft,inReplyTo:forward?undefined:email.messageId,references:forward?undefined:[email.references,email.messageId].filter(Boolean).join(" "),body:"\n\n---------- Исходное сообщение ----------\n"+email.body.split("\n").map(line=>"> "+line).join("\n")});
      setComposeOpen(true);
    }
  },[selectedId,accounts,inlineOperations]);
  const inlineDraft=selectedId!==null?inlineReplies[selectedId]:undefined;
  const updateInline=(key:keyof Draft,value:string)=>{if(selectedId===null)return;setInlineReplies(old=>({...old,[selectedId]:{...old[selectedId], [key]:value}}));};
  const closeInline=(id:number)=>setInlineReplies(old=>{const next={...old};delete next[id];return next;});

  function persistInline(draft:Draft){
    if(!draft.id||(!draft.body.trim()&&!inlineSaved.current.has(draft.id)))return Promise.resolve();
    const id=draft.id, snapshot=JSON.stringify(draft);
    setInlineSaveStatus("Сохранение…");
    const task=inlineQueue.current.catch(()=>{}).then(async()=>{
      if(inlineSaved.current.get(id)!==snapshot){
        await handleSaveDraft(draft,true);
        inlineSaved.current.set(id,snapshot);
      }
    });
    inlineQueue.current=task;
    return task.then(()=>setInlineSaveStatus("Сохранено")).catch(e=>{setInlineSaveStatus("Ошибка сохранения");setInlineError(String(e));throw e;});
  }
  useEffect(()=>{
    const timer=window.setTimeout(()=>{
      for(const [key,draft] of Object.entries(inlineReplies)){
        if(!inlineOperations[Number(key)]&&draft.id&&(draft.body.trim()||inlineSaved.current.has(draft.id))&&inlineSaved.current.get(draft.id)!==JSON.stringify(draft))void persistInline(draft).catch(()=>{});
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
      if(expand){setInitialDraft(draft);setComposeOpen(true);}
    }catch(e){setInlineError(String(e));}
    finally{inlineSendLock.current=false;setInlineSaving(false);}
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
    await invoke("save_outgoing_draft",{id:storedDraft.id,accountKey:draft.accountKey??null,draft:{to:split(draft.to),cc:split(draft.cc),bcc:split(draft.bcc),subject:draft.subject,body:draft.body,in_reply_to:draft.inReplyTo??null,references:draft.references??null,attachments:draft.attachments??[]}});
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

        case "KeyE":
          if (selectedEmail) {
            event.preventDefault();
            handleMove(selectedEmail.id, "archive");
          }
          break;

        case "KeyS":
          if (selectedEmail) {
            event.preventDefault();
            handleStar(selectedEmail.id);
          }
          break;

        case "Backspace":
          if (selectedEmail) {
            event.preventDefault();
            handleMove(selectedEmail.id, "trash");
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

  if (initializing) {
    return (
      <main className="flex h-screen w-screen items-center justify-center bg-[var(--background)]">
        <div className="flex flex-col items-center gap-5">
          <div className="flex h-16 w-16 items-center justify-center rounded-2xl bg-[#5271ff] text-2xl font-bold text-white">
            B
          </div>

          <h1 className="text-xl font-semibold text-[var(--text)]">
            Barabachka
          </h1>

          <div className="h-6 w-6 animate-spin rounded-full border-2 border-[var(--border)] border-t-[#5271ff]" />

          <p className="text-xs text-[var(--muted)]">
            Подключение к почтовому серверу...
          </p>
        </div>
      </main>
    );
  }

  return (
    <main className="h-screen w-screen overflow-hidden bg-[var(--background)]">
      {/* Минимальная рабочая ширина 800px */}
      <div className="h-full w-full overflow-x-auto">
        <div
          ref={containerRef}
          className="h-full w-full min-w-[800px]"
        >
          {connected ? (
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
                collapsedSize={56/containerWidth*100}
                onCollapse={()=>setCollapsed(true)}
                onExpand={()=>setCollapsed(false)}
                maxSize={sidebarMaxSize}
              >
                <Sidebar
                  activeFolder={folder}
                  onDropEmail={handleMove}
                  onFolderChange={next=>{setReadingFocus(false);toggleContact(false);handleFolderChange(next);}}
                  onSettings={() => setSettingsOpen(true)}
                  onCompose={handleCompose}
                  account={session?.login ?? config.login}
                  connected={connected}
                  unreadCount={unreadCount}
                  remoteFolders={remoteFolders}
                  accounts={savedAccounts.map(a=>a.login)}
                  collapsed={workspaceFocus||collapsed}
                  onExpandWorkspace={()=>{setReadingFocus(false);toggleContact(false);if(!workspaceFocus){const group=groupRef.current;if(group){const sizes=group.getLayout();const target=Math.min(30,240/containerWidth*100);const delta=target-sizes[0];if(delta>0)group.setLayout([target,sizes[1],sizes[2]-delta]);}}}}
                  onAddAccount={()=>{setSettingsOpen(true);editAccount();}}
                />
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
                  emails={[...movePreviews,...visibleEmails]}
                  pagination={pageEnabled?{hasMore:pages.hasMore,loading:pages.loading,error:pages.error,loadMore:pages.loadMore}:undefined}
                  folders={remoteFolders}
                  onMove={handleMove}
                  folder={folder}
                  selectedId={selectedId}
                  search={search}
                  onSearch={setSearch}
                  onSelect={email=>{if(!optimisticMoves[email.id])handleSelect(email);}}
                  onStar={handleStar} onUnread={handleUnread}
                />
                </div><button className="p-2 text-xs text-[var(--muted)] hover:text-white" onClick={() => setHistoryDays(d => d + 7)}>Загрузить ещё</button></div>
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
                <div className="flex h-full min-w-0"><div className="flex min-w-0 flex-1 flex-col"><div className="flex shrink-0 justify-end border-b border-[var(--border)] bg-[var(--background)] px-2 py-1"><button className="mr-2 rounded px-2 text-xs text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>setJournalOpen(true)}>Журнал отправки</button><button title={readingFocus?"Вернуть панели":"Развернуть письмо"} aria-pressed={readingFocus} onClick={()=>setReadingFocus(v=>!v)} className="mr-2 rounded px-2 text-xs text-[var(--muted)] hover:bg-[var(--hover)]">{readingFocus?"Вернуть панели":"Фокус"}</button><button title={contactOpen?"Скрыть контакт":"Показать контакт"} aria-label={contactOpen?"Скрыть контакт":"Показать контакт"} aria-pressed={contactOpen} onClick={()=>toggleContact(!contactOpen)} className="rounded p-1.5 text-[var(--muted)] hover:bg-[var(--hover)]"><PanelRight size={17}/></button></div><div className="min-h-0 flex-1">
                <EmailView
                  onContact={()=>toggleContact(true)}
                  mode={mailView} onMode={setMailView} allEmails={emails} resolvedThread={threadEmails} onLoad={loadMail}
                  email={selectedEmail}
                  folders={remoteFolders}
                  isSpam={!!selectedEmail && (folder==="spam" || remoteFolders.some(f=>f.account===selectedEmail.account && f.name===selectedEmail.remote?.folder && f.attributes.some(a=>a.toLowerCase().replace(/^\\\\/,"")==="junk")))}
                  onExportRemote={async (email,section,preview)=>{const owner=savedAccounts.find(a=>a.login===email.account);if(!owner||!email.remote)throw new Error("Account unavailable");return invoke<boolean>("export_remote_attachment",{...owner,...email.remote,section,preview:preview??false});}}
                  onClose={() => setSelectedId(null)}
                  onStar={handleStar} onUnread={handleUnread}
                  onMove={handleMove}
                  onReply={handleReply}
                />
                </div>
                {selectedEmail&&<div className="shrink-0 border-t border-[var(--border)] bg-[var(--surface)] p-3">
                  {inlineStatuses[selectedEmail.id]&&<div className="mb-2 text-xs" role="status">{["accepted","synced"].includes(inlineStatuses[selectedEmail.id])?"Письмо принято сервером":"Результат отправки не подтверждён. Не отправляйте повторно."}<button className="ml-2 underline" onClick={()=>void checkInline(selectedEmail)}>Проверить статус</button></div>}{!inlineDraft?<button className="rounded border border-[var(--border)] px-3 py-2 text-sm text-[var(--muted)] hover:bg-[var(--hover)]" onClick={()=>handleReply(selectedEmail,"reply")}>Ответить</button>:<div className="flex flex-col gap-2">
                    <div className="flex items-center gap-2"><label className="text-xs text-[var(--muted)]" htmlFor="inline-to">Кому</label><input id="inline-to" className="min-w-0 flex-1 rounded bg-[var(--input)] px-2 py-1 text-sm" value={inlineDraft.to} onChange={e=>updateInline("to",e.target.value)} disabled={inlineSaving||!!inlineOperations[selectedEmail.id]}/><button disabled={inlineSaving||!!inlineOperations[selectedEmail.id]} className="text-xs text-[var(--accent)]" onClick={()=>void transferInline(selectedEmail,inlineDraft,true)}>Развернуть</button></div>
                    <label className="flex items-center gap-2 text-xs">От<select className="min-w-0 flex-1 rounded bg-[var(--input)] p-1" value={inlineAccount} disabled={inlineSaving||!!inlineOperations[selectedEmail.id]} onChange={e=>updateInline("accountKey",e.target.value?"smtp:"+e.target.value:"")}><option value="">Выберите аккаунт</option>{accounts.map(a=>{const key=JSON.stringify([a.host,a.port,a.login]);return <option key={key} value={key}>{a.login}</option>;})}</select></label>
                    <textarea aria-label="Текст ответа" placeholder="Напишите ответ…" className="min-h-24 max-h-[30vh] w-full resize-y rounded border border-[var(--border)] bg-[var(--input)] p-2 text-sm" value={inlineDraft.body} onChange={e=>updateInline("body",e.target.value)} disabled={inlineSaving||!!inlineOperations[selectedEmail.id]}/>
                    <div className="flex flex-wrap items-center gap-2"><button disabled={inlineSaving||!!inlineOperations[selectedEmail.id]||!inlineAccount||!inlineDraft.to.trim()||!inlineDraft.body.trim()} className="rounded bg-[var(--accent)] px-3 py-2 text-sm text-white disabled:opacity-50" onClick={()=>void sendInline(selectedEmail,inlineDraft)}>Отправить</button><button disabled={inlineSaving||!inlineDraft.body.trim()} className="rounded bg-[var(--accent)] px-3 py-2 text-sm text-white disabled:opacity-50" onClick={()=>void transferInline(selectedEmail,inlineDraft,false)}>{inlineSaving?"Сохранение…":"Сохранить черновик"}</button><button disabled={inlineSaving||!!inlineOperations[selectedEmail.id]} className="text-xs text-[var(--muted)]" onClick={()=>void transferInline(selectedEmail,inlineDraft,false)}>Закрыть</button><span className="text-xs text-[var(--muted)]">{inlineSaveStatus||"Локальный черновик"}</span></div>
                    {inlineError&&<p role="alert" className="text-xs text-red-500">{inlineError}</p>}
                  </div>}
                </div>}
                </div>{contactOpen&&<><div role="separator" aria-label="Ширина карточки клиента" aria-orientation="vertical" aria-valuemin={220} aria-valuemax={440} aria-valuenow={contactWidth} tabIndex={0} className="w-1 shrink-0 cursor-col-resize touch-none bg-[var(--border)] hover:bg-[var(--accent)]" onKeyDown={e=>{if(e.key==="ArrowLeft"||e.key==="ArrowRight"){e.preventDefault();saveContactWidth(Math.max(220,Math.min(440,contactWidth+(e.key==="ArrowLeft"?10:-10))));}}} onPointerDown={e=>{if(e.button!==0)return;e.preventDefault();e.currentTarget.setPointerCapture(e.pointerId);e.currentTarget.dataset.startX=String(e.clientX);e.currentTarget.dataset.startWidth=String(contactWidth);}} onPointerMove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))setContactWidth(Math.max(220,Math.min(440,Number(e.currentTarget.dataset.startWidth)+Number(e.currentTarget.dataset.startX)-e.clientX)));}} onPointerUp={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId)){e.currentTarget.releasePointerCapture(e.pointerId);saveContactWidth(Math.max(220,Math.min(440,Number(e.currentTarget.dataset.startWidth)+Number(e.currentTarget.dataset.startX)-e.clientX)));}}}/><div className="h-full shrink-0" style={{width:contactFocus?contactTargetWidth:contactWidth,maxWidth:contactFocus?"55%":"45%"}}><ContactPanel pinned={contactPinned} onTogglePin={toggleContactPin} onRequestCard={address=>{setInitialDraft({...EMPTY_DRAFT,to:address,subject:selectedEmail?.subject?`Re: ${selectedEmail.subject}`:"Карточка организации",body:"Добрый день!\n\nПришлите, пожалуйста, карточку вашей организации для выставления счёта.\n\nСпасибо!",inReplyTo:selectedEmail?.messageId,references:[selectedEmail?.references,selectedEmail?.messageId].filter(Boolean).join(" ")});setComposeOpen(true);}} email={selectedEmail} emails={emails} ownAddresses={accounts.map(a=>a.login)} accounts={savedAccounts.map(({host,port,login})=>({host,port,login}))} convert={(header,login)=>fromHeader(header as IncomingHeader,login,0)} onClose={()=>toggleContact(false)} onSelect={email=>{if(email.id!==0){handleSelect(email);return;}const entry={...email,id:--nextId.current};setEmails(old=>[...old,entry]);handleSelect(entry);}}/></div></>}</div>
              </Panel>
            </PanelGroup>
          ) : (
            <div className="flex h-full items-center justify-center">
              <button onClick={()=>setSettingsOpen(true)} className="rounded bg-[#5271ff] px-5 py-3 text-white">Настроить почту</button>
            </div>
          )}
        </div>
      </div>

      {journalOpen&&<OutgoingJournal onClose={()=>setJournalOpen(false)}/>}
      <SettingsModal theme={theme} onThemeSaved={setTheme} syncProgress={syncProgress} defaultView={defaultView} onDefaultViewSaved={setDefaultView} onProcessingSaved={setProcessingFolders} folders={remoteFolders} open={settingsOpen&&!connectOpen} accounts={savedAccounts} active={accounts.map(a=>a.login)} onClose={()=>setSettingsOpen(false)} onAdd={()=>editAccount()} onEdit={editAccount} onRemove={removeAccount}/>
      <ConnectModal
        open={connectOpen}
        connected={true}
        remember={remember}
        initialConfig={config}
        onClose={() => setConnectOpen(false)}
        onConnected={handleConnected}
      />

      <ComposeModal
        accounts={accounts}
        open={composeOpen}
        initialDraft={initialDraft}
        onClose={() => setComposeOpen(false)}
        onSave={handleSaveDraft}
        onAccepted={draft=>{void refreshLocalSent();if(!draft.inReplyTo)return;const original=emails.find(e=>e.messageId===draft.inReplyTo&&e.remote);if(original)void markReplyAccepted(original);}}
        onSubmitted={id=>setEmails(old=>old.filter(e=>e.localDraft?.id!==id))}
      />
    </main>
  );
}