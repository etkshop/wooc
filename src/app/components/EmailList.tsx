"use client";

import { useState, useEffect, useRef, useMemo, memo, useCallback } from "react";
import { Search, Reply, Star, Inbox, Paperclip, Mail, Archive, FolderInput } from "lucide-react";
import { folderName } from "./folderNames";
import type { Folder, RemoteFolder } from "./Sidebar";
import AdvancedSearch from "./AdvancedSearch";
import type { Label, SearchFilters } from "./workspaceTypes";

export interface AttachmentInfo { id: number | null; filename: string; mime_type: string; size: number; section: string | null; stored: boolean }

export interface Email {
  revision?:number;
  localFolder?:string;
  syncStatus?:string;
  traceId?:string;
  outgoingId?:string;
  to?:string[]; cc?:string[]; replyTo?:string[];
  localDraft?: import('./ComposeModal').Draft;
  segments?: {kind:"body"|"quote"|"signature";text:string}[];
  references?:string;
  messageId?:string;
  inReplyTo?:string;
  attachments?: AttachmentInfo[];
  attachmentError?: boolean;
  id: number;
  account?: string;
  html?: string | null;
  remote?: { folder: string; uid: number; validity: number };
  sender: string;
  address: string;
  subject: string;
  preview: string;
  body: string;
  date: string;
  timestamp?: number;
  group: string;
  avatar: string;
  color: string;
  unread: boolean;
  starred: boolean;
  answered?: boolean;
  attachment?: boolean;
  folder: Folder;
}

export const MOCK_EMAILS: Email[] = [
  {
    id: 1,
    sender: "ООО Промснаб",
    address: "sales@promsnab.example",
    subject: "Запрос на поставку оборудования",
    preview:
      "Добрый день! Просим уточнить стоимость и сроки поставки крановых панелей.",
    body:
      "Добрый день!\n\nПросим уточнить стоимость и сроки поставки крановых панелей ДТА-160 У3.\n\nКоличество: 2 шт.\n\nОжидаем коммерческое предложение.\n\nС уважением,\nОтдел снабжения",
    date: "11:42",
    group: "Сегодня",
    avatar: "ПС",
    color: "#4568a8",
    unread: true,
    starred: false,
    attachment: true,
    folder: "inbox",
  },
  {
    id: 2,
    sender: "Александр Петров",
    address: "petrov@example.com",
    subject: "Re: Счёт №1245",
    preview:
      "Счёт получили. Передали документы в бухгалтерию на оплату.",
    body:
      "Добрый день!\n\nСчёт получили. Передали документы в бухгалтерию на оплату.\n\nПосле оплаты направим платёжное поручение.",
    date: "10:18",
    group: "Сегодня",
    avatar: "АП",
    color: "#7256a8",
    unread: true,
    starred: true,
    folder: "inbox",
  },
  {
    id: 3,
    sender: "Техресурс",
    address: "info@techresource.example",
    subject: "Уточнение комплектации",
    preview:
      "Подскажите, входит ли шкаф управления в указанную комплектацию?",
    body:
      "Здравствуйте!\n\nПодскажите, входит ли шкаф управления в указанную комплектацию?\n\nСпасибо.",
    date: "09:51",
    group: "Сегодня",
    avatar: "ТР",
    color: "#327e79",
    unread: false,
    starred: false,
    folder: "inbox",
  },
  {
    id: 4,
    sender: "Деловые Линии",
    address: "delivery@example.com",
    subject: "Уведомление о доставке",
    preview:
      "Ваш груз принят к перевозке. Информация о доставке доступна в личном кабинете.",
    body:
      "Ваш груз принят к перевозке.\n\nИнформация о доставке доступна в личном кабинете.",
    date: "16:24",
    group: "Вчера",
    avatar: "ДЛ",
    color: "#a47739",
    unread: false,
    starred: false,
    attachment: true,
    folder: "inbox",
  },
  {
    id: 5,
    sender: "ООО Энергомонтаж",
    address: "office@energomontage.example",
    subject: "Карточка предприятия",
    preview:
      "Направляем реквизиты нашей организации для выставления счёта.",
    body:
      "Добрый день!\n\nНаправляем реквизиты нашей организации для выставления счёта.",
    date: "14:10",
    group: "Вчера",
    avatar: "ЭМ",
    color: "#9b5268",
    unread: false,
    starred: false,
    attachment: true,
    folder: "inbox",
  },
  {
    id: 6,
    sender: "Иван Смирнов",
    address: "ivan@example.com",
    subject: "Коммерческое предложение",
    preview:
      "Направляем коммерческое предложение согласно вашему запросу.",
    body:
      "Здравствуйте!\n\nНаправляем коммерческое предложение согласно вашему запросу.",
    date: "12 дек.",
    group: "Ранее",
    avatar: "ИС",
    color: "#57677e",
    unread: false,
    starred: false,
    folder: "sent",
  },
];

const folderTitles: Partial<Record<Folder, string>> = {
  "all-inbox": "Все входящие",
  inbox: "Входящие",
  sent: "Отправленные",
  drafts: "Черновики",
  archive: "Архив",
  trash: "Удалённые",
  spam: "Спам",
};

interface EmailListProps {
  emails: Email[];
  pagination?: { hasMore:boolean; loading:boolean; error:string|null; loadMore:()=>void };
  folders: RemoteFolder[];
  onMove: (id:number,folder:Folder)=>void;
  folder: Folder;
  selectedId: number | null;
  search: string;
  onSearch: (value: string) => void;
  onSelect: (email: Email) => void;
  onStar: (id: number) => void;
  onUnread: (id: number) => void;
  filters?: SearchFilters;
  onFiltersChange?: (next: SearchFilters) => void;
  labels?: Label[];
  mailLabels?: Record<number, Label[]>;
  onToggleLabel?: (mailId: number, labelId: number, add: boolean) => void;
  accounts?: { login: string; key: string }[];
  searchNotice?: string;
  activeLabel?: Label | null;
  onClearLabel?: () => void;
  selectedIds?: number[];
  onCheck?: (id: number, checked: boolean) => void;
}

type RowActions=Pick<EmailListProps,"onSelect"|"onStar"|"onUnread"|"onMove">;
const syncLabels:Record<string,string>={
 queued:"В очереди",dispatch:"Синхронизация",verify:"Сверка",review:"Проверьте перемещение",
 sending:"Отправляется",uncertain:"Отправка не подтверждена",accepted:"Отправлено",append_pending:"Отправлено",synced:"Отправлено",
};
const MailRow=memo(function MailRow({email,selected,searching,top,height,actions,pointerDrag,suppressClick,setMenu,labels,checked,onCheck}:{email:Email;selected:boolean;searching:boolean;top:number;height:number;actions:RowActions;pointerDrag:React.RefObject<{id:number;account?:string;x:number;y:number;active:boolean;subject:string}|null>;suppressClick:React.RefObject<boolean>;setMenu:React.Dispatch<React.SetStateAction<{email:Email;x:number;y:number}|null>>;labels:Label[];checked:boolean;onCheck:(id:number,checked:boolean)=>void}){
  const onSelect=useCallback((email:Email)=>actions.onSelect(email),[actions]);
  const {onStar,onUnread,onMove}=actions;
  return (
                  <div
                    
                    style={{position:"absolute",top:top,height:height,left:0,right:0,overflow:"hidden"}}
                    draggable={false}
                    onPointerDown={e=>{if(e.button!==0||!email.remote||(e.target as HTMLElement).closest("button"))return;e.preventDefault();document.body.style.setProperty("user-select","none");document.body.style.setProperty("-webkit-user-select","none");window.getSelection()?.removeAllRanges();pointerDrag.current={id:email.id,account:email.account,x:e.clientX,y:e.clientY,active:false,subject:email.subject};}}
                    onContextMenu={e=>{if(!email.remote)return;e.preventDefault();setMenu({email,x:Math.max(0,Math.min(e.clientX,window.innerWidth-260)),y:Math.max(0,Math.min(e.clientY,window.innerHeight-340))});}}
                    role="button"
                    tabIndex={0}
                    onClick={() => {if(!suppressClick.current)onSelect(email);}}
                    onKeyDown={(e) => {
                      if (
                        e.target === e.currentTarget &&
                        (e.key === "Enter" || e.key === " ")
                      ) {
                        e.preventDefault();
                        onSelect(email);
                      }
                    }}
                    className={`email-row group relative flex select-none cursor-grab active:cursor-grabbing gap-2 border-b border-[var(--border)] px-3 py-1.5 ${
                      selected
                        ? "bg-[var(--selected)]"
                        : "hover:bg-[var(--hover)]"
                    }`}
                  >
                    {selected && (
                      <div className="absolute inset-y-0 left-0 w-0.5 bg-[#5271ff]" />
                    )}

                    <input type="checkbox" checked={checked} onChange={e=>onCheck(email.id,e.target.checked)} onClick={e=>e.stopPropagation()} aria-label={"Выбрать письмо: "+email.subject} className={`mt-1 h-3.5 w-3.5 shrink-0 self-start accent-[var(--accent)] ${checked?"":"opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"}`}/>
                    <div
                      className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[11px] font-semibold text-white"
                      style={{ backgroundColor: email.color }}
                    >
                      {email.avatar}
                    </div>

                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        {email.unread && (
                          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[#6684ff]" />
                        )}

                        <span
                          className={`min-w-0 flex-1 truncate text-[13px] ${
                            email.unread
                              ? "font-semibold text-[var(--text)]"
                              : "font-medium text-[var(--text)]"
                          }`}
                        >
                          {email.sender}
                        </span>

                        {labels.slice(0, 3).map(l => (
                          <span key={l.id} title={l.name} className="flex h-4 max-w-24 shrink-0 items-center gap-1 rounded-full px-1.5 text-[10px] font-medium text-white" style={{ backgroundColor: l.color }}>
                            <span className="truncate">{l.name}</span>
                          </span>
                        ))}
                        <span className="shrink-0 text-[11px] tabular-nums text-[var(--muted)]">
                          {email.date}
                        </span>
                      </div>

                      <div className="mt-0.5 flex items-center gap-2 pr-7 group-hover:pr-28 group-has-[:focus-visible]:pr-28">{email.answered&&<span title="На письмо отвечено" aria-label="На письмо отвечено" className="shrink-0 text-[var(--muted)]"><Reply size={13}/></span>}
                        <span
                          className={`min-w-0 flex-1 truncate text-[13px] ${
                            email.unread
                              ? "font-semibold text-[var(--text)]"
                              : "text-[var(--text)]"
                          }`}
                        >
                          {email.syncStatus&&<span role="status" className="mr-2 text-xs text-[var(--muted)]">{email.outgoingId&&email.syncStatus==="queued"?"Отправляется":syncLabels[email.syncStatus]}</span>}{email.subject}
                        </span>

                                              </div>

                      {searching && <p className="mt-0.5 truncate pr-7 text-[11px] text-[var(--accent)]" title={`${email.account ?? ""} · ${email.remote ? folderName(email.remote.folder) : folderTitles[email.folder] ?? email.folder}`}>{email.account ? email.account + " · " : ""}{email.remote ? folderName(email.remote.folder) : folderTitles[email.folder] ?? email.folder}</p>}
                      <div className="flex h-6 items-center justify-end gap-1 absolute right-3 bottom-1">
                        <div className="flex shrink-0 items-center gap-0.5">
                          {email.attachment && <span title="Есть вложения" className="flex h-6 w-6 items-center justify-center text-[var(--muted)]"><Paperclip size={15}/></span>}
                          {email.remote&&<div className="items-center gap-0.5 hidden group-hover:flex group-has-[:focus-visible]:flex">
                            <button title="Отметить непрочитанным" aria-label="Отметить непрочитанным" className="flex h-6 w-6 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={e=>{e.stopPropagation();onUnread(email.id);}}><Mail size={15}/></button>
                            <button title="Архивировать" aria-label="Архивировать" className="flex h-6 w-6 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={e=>{e.stopPropagation();onMove(email.id,"archive");}}><Archive size={15}/></button>
                            <button title="Переместить в папку" aria-label="Переместить в папку" className="flex h-6 w-6 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={e=>{e.stopPropagation();const rect=e.currentTarget.getBoundingClientRect();setMenu({email,x:Math.max(0,Math.min(rect.left,window.innerWidth-260)),y:Math.max(0,Math.min(rect.bottom,window.innerHeight-340))});}}><FolderInput size={15}/></button>
                          </div>}
                        <button
                          aria-label={
                            email.starred
                              ? "Убрать из важных"
                              : "Отметить важным"
                          }
                          onClick={(e) => {
                            e.stopPropagation();
                            onStar(email.id);
                          }}
                          className={`flex h-6 w-6 shrink-0 items-center justify-center rounded transition-colors ${
                            email.starred
                              ? "text-amber-400"
                              : "text-[var(--muted)] hover:text-amber-400"
                          }`}
                        >
                          <Star
                            size={15}
                            fill={
                              email.starred
                                ? "currentColor"
                                : "none"
                            }
                          />
                        </button></div>
                      </div>
                    </div>
                  </div>
                );
});

export default function EmailList({
  emails,
  pagination,
  folders,
  onMove,
  folder,
  selectedId,
  search,
  onSearch,
  onSelect,
  onStar,
  onUnread,
  filters,
  onFiltersChange,
  labels = [],
  mailLabels = {},
  onToggleLabel,
  accounts = [],
  searchNotice,
  activeLabel,
  onClearLabel,
  selectedIds = [],
  onCheck,
}: EmailListProps) {
  const actionsRef=useRef<RowActions>({onSelect,onStar,onUnread,onMove});
  actionsRef.current={onSelect,onStar,onUnread,onMove};
  const stableActions=useMemo<RowActions>(()=>({onSelect:e=>actionsRef.current.onSelect(e),onStar:id=>actionsRef.current.onStar(id),onUnread:id=>actionsRef.current.onUnread(id),onMove:(id,f)=>actionsRef.current.onMove(id,f)}),[]);
  const filtering = !!search.trim() || !!filters && [filters.subject,filters.sender,filters.recipient,filters.body,filters.attachmentName,filters.attachmentType,filters.folder].some(v=>!!v?.trim()) || !!filters?.account || !!filters?.labels?.length || filters?.hasAttachment != null || filters?.unread != null || filters?.starred != null || !!filters?.dateFrom || !!filters?.dateTo;
  const [menu,setMenu]=useState<{email:Email;x:number;y:number}|null>(null);
  useEffect(()=>{const close=()=>setMenu(null);const key=(e:KeyboardEvent)=>{if(e.key==="Escape")close();};window.addEventListener("click",close);window.addEventListener("keydown",key);return()=>{window.removeEventListener("click",close);window.removeEventListener("keydown",key);};},[]);
  const pointerDrag=useRef<{id:number;account?:string;x:number;y:number;active:boolean;subject:string}|null>(null);
  const suppressClick=useRef(false);
  const [ghost,setGhost]=useState<{x:number;y:number;subject:string;valid:boolean}|null>(null);
  useEffect(()=>{
    let highlighted:HTMLElement|null=null;
    const targetAt=(x:number,y:number,d:NonNullable<typeof pointerDrag.current>)=>{
      const el=document.elementFromPoint(x,y)?.closest<HTMLElement>("[data-mail-drop-target]");
      const target=el?.dataset.mailDropTarget;
      if(!target)return null;
      try{const [account]=JSON.parse(target.slice(8));return account===d.account?el:null;}catch{return null;}
    };
    const clear=()=>{document.body.style.removeProperty("user-select");document.body.style.removeProperty("-webkit-user-select");highlighted?.classList.remove("ring-2","ring-blue-400");highlighted=null;pointerDrag.current=null;setGhost(null);};
    const move=(e:PointerEvent)=>{const d=pointerDrag.current;if(!d)return;if(!d.active&&Math.hypot(e.clientX-d.x,e.clientY-d.y)<7)return;d.active=true;e.preventDefault();window.getSelection()?.removeAllRanges();const el=targetAt(e.clientX,e.clientY,d);if(highlighted!==el){highlighted?.classList.remove("ring-2","ring-blue-400");el?.classList.add("ring-2","ring-blue-400");highlighted=el;}setGhost({x:e.clientX,y:e.clientY,subject:d.subject,valid:!!el});};
    const up=(e:PointerEvent)=>{const d=pointerDrag.current;if(!d)return;const target=d.active?targetAt(e.clientX,e.clientY,d)?.dataset.mailDropTarget:undefined;if(d.active){suppressClick.current=true;window.setTimeout(()=>{suppressClick.current=false;},0);}clear();if(target)stableActions.onMove(d.id,target as Folder);};
    const key=(e:KeyboardEvent)=>{if(e.key==="Escape")clear();};
    const blockSelection=(e:Event)=>{if(pointerDrag.current)e.preventDefault();};document.addEventListener("selectstart",blockSelection);window.addEventListener("pointermove",move,{passive:false});window.addEventListener("pointerup",up);window.addEventListener("pointercancel",clear);window.addEventListener("blur",clear);window.addEventListener("keydown",key);
    return()=>{document.removeEventListener("selectstart",blockSelection);document.body.style.removeProperty("user-select");document.body.style.removeProperty("-webkit-user-select");window.removeEventListener("pointermove",move);window.removeEventListener("pointerup",up);window.removeEventListener("pointercancel",clear);window.removeEventListener("blur",clear);window.removeEventListener("keydown",key);highlighted?.classList.remove("ring-2","ring-blue-400");};
  },[stableActions]);
  const searching = filtering;
  const viewport=useRef<HTMLDivElement>(null);
  const [scrollTop,setScrollTop]=useState(0);
  const [viewportHeight,setViewportHeight]=useState(600);
  const rowHeight=searching?88:68;
  const rows=useMemo(()=>{
    const result:({kind:"group";name:string;top:number;height:number}|{kind:"email";email:Email;top:number;height:number})[]=[];
    let top=0;
    for(const group of ["Сегодня","Вчера","На этой неделе","Ранее"]){
      const items=emails.filter(e=>e.group===group);
      if(!items.length)continue;
      result.push({kind:"group",name:group,top,height:30});top+=30;
      for(const email of items){result.push({kind:"email",email,top,height:rowHeight});top+=rowHeight;}
    }
    return {items:result,height:top};
  },[emails,rowHeight]);
  useEffect(()=>{
    const el=viewport.current;if(!el)return;
    const observer=new ResizeObserver(()=>setViewportHeight(el.clientHeight));
    observer.observe(el);setViewportHeight(el.clientHeight);
    return()=>observer.disconnect();
  },[]);
  useEffect(()=>{if(viewport.current)viewport.current.scrollTop=0;setScrollTop(0);},[folder,searching]);
  useEffect(()=>{
    const el=viewport.current;if(!el||selectedId===null)return;
    const row=rows.items.find(r=>r.kind==="email"&&r.email.id===selectedId);
    if(!row)return;
    if(row.top<el.scrollTop)el.scrollTop=row.top;
    else if(row.top+row.height>el.scrollTop+el.clientHeight)el.scrollTop=row.top+row.height-el.clientHeight;
  },[selectedId,folder]);
  useEffect(()=>{
    if(!pagination?.hasMore||pagination.loading||pagination.error)return;
    if(rows.height-scrollTop-viewportHeight<=600)pagination.loadMore();
  },[pagination,searching,rows.height,scrollTop,viewportHeight]);
  let start=0,end=rows.items.length;
  while(start<end){
    const mid=(start+end)>>>1;
    const r=rows.items[mid];
    if(r.top+r.height<scrollTop-600)start=mid+1;else end=mid;
  }
  const visible=rows.items.slice(start,start+Math.ceil((viewportHeight+1200)/rowHeight)+6);
  useEffect(()=>{
    if(localStorage.getItem("barabachka.trace")!=="1")return;
    for(const row of visible)if(row.kind==="email"&&row.email.traceId){
      console.debug(JSON.stringify({op:row.email.traceId,stage:"react_visible",ms:Date.now()}));
    }
  },[rows]);

  return (
    <section className="flex h-full min-w-0 flex-col bg-[var(--list)]">
      <header className="flex h-14 shrink-0 items-center justify-between border-b border-[var(--border)] px-5">
        <h1 className="truncate text-base font-semibold">
          {searching ? "Результаты поиска" : folderTitles[folder] ?? (folder.startsWith("mailbox:") ? (()=>{const [login,name]=JSON.parse(folder.slice(8)) as [string,string];const delimiter=folders.find(f=>f.account===login && f.name===name)?.delimiter;return name.toUpperCase()==="INBOX"?"Входящие":folderName(delimiter ? name.split(delimiter).pop() || name : name);})() : folder.startsWith("account:") ? "Входящие" : folderName(folder.slice(5)))}
        </h1>

        {selectedIds.length>0&&<span className="mr-2 text-[11px] text-[var(--accent)]">Выбрано: {selectedIds.length} · ПКМ → метки</span>}
        <span className="text-xs tabular-nums text-[var(--muted)]">
          {emails.length}
        </span>
      </header>

      {/* Поиск */}
      <div className="shrink-0 border-b border-[var(--border)] px-3 py-2">
        <div className="flex items-center gap-2 rounded-md border border-[var(--border)] bg-[var(--input)] px-3">
          <Search size={16} className="shrink-0 text-[var(--muted)]" />

          <input
            id="mail-search"
            value={search}
            onChange={(e) => onSearch(e.target.value)}
            placeholder="Поиск по всей почте..."
            className="h-8 min-w-0 flex-1 bg-transparent text-sm placeholder:text-[var(--muted)]"
          />

          <kbd className="rounded border border-[var(--border)] px-1.5 py-0.5 text-[10px] text-[var(--muted)]">
            /
          </kbd>
          {filters && onFiltersChange && (
            <AdvancedSearch
              filters={filters}
              onChange={onFiltersChange}
              labels={labels}
              accounts={accounts}
              folders={Array.from(new Set(folders.filter(f => !f.attributes.some(a => /noselect/i.test(a))).map(f => f.name)))}
            />
          )}
        </div>
        {activeLabel && (
          <div className="mt-1.5 flex items-center gap-1.5 text-[11px]">
            <span className="text-[var(--muted)]">Метка:</span>
            <span className="flex items-center gap-1 rounded-full px-2 py-0.5 text-white" style={{ background: activeLabel.color }}>{activeLabel.name}</span>
            <button type="button" onClick={onClearLabel} className="text-[var(--muted)] underline">сбросить</button>
          </div>
        )}
        {searchNotice && <p role="status" className="mt-1.5 text-[11px] text-amber-400">{searchNotice}</p>}
      </div>

      {/* Письма */}
      <div ref={viewport} onScroll={e=>setScrollTop(e.currentTarget.scrollTop)} className="min-h-0 flex-1 overflow-y-auto">
        {emails.length === 0 && (
          <div className="flex flex-col items-center gap-3 py-20 text-[var(--muted)]">
            <Inbox size={30} strokeWidth={1.3} />
            <span className="text-sm">{searching ? "Нет результатов" : "Нет писем"}</span>
          </div>
        )}

        <div className="relative" style={{height:rows.height}}>
          {visible.map(row=>{
            if(row.kind==="group")return <div key={row.name} style={{position:"absolute",top:row.top,height:row.height,left:0,right:0}} className="border-b border-[var(--border)] bg-[var(--list)] px-3 py-1.5 text-[11px] font-medium text-[var(--muted)]">{row.name}</div>;
            const email=row.email;
                const selected = selectedId === email.id;

                return <MailRow key={email.outgoingId??email.id} email={email} selected={selected} searching={searching} top={row.top} height={row.height} actions={stableActions} pointerDrag={pointerDrag} suppressClick={suppressClick} setMenu={setMenu} labels={mailLabels[email.id] ?? []} checked={selectedIds.includes(email.id)} onCheck={onCheck ?? (()=>{})}/>;
          })}
        </div>
      </div>

      {ghost && <div style={{left:ghost.x+12,top:ghost.y+12}} className={`pointer-events-none fixed z-[100] max-w-64 truncate rounded-lg border px-3 py-2 text-sm shadow-xl ${ghost.valid?"border-blue-400 bg-[#303a60]":"border-zinc-600 bg-[#23242c]"}`}>{ghost.subject}</div>}
      {menu && <div role="menu" style={{left:menu.x,top:menu.y}} className="fixed z-50 max-h-96 w-64 overflow-auto rounded-lg border border-[var(--border)] bg-[var(--list)] p-1 shadow-xl">
        <button role="menuitem" className="block w-full rounded px-3 py-2 text-left text-sm hover:bg-[var(--hover)]" onClick={()=>{onUnread(menu.email.id);setMenu(null);}}>Отметить непрочитанным</button>
        {labels.length > 0 && <><div className="px-3 py-2 text-xs text-[var(--muted)]">Метки</div>
        {labels.map(l => { const assigned = (mailLabels[menu.email.id] ?? []).some(x => x.id === l.id); return <button role="menuitemcheckbox" aria-checked={assigned} key={l.id} className="flex w-full items-center gap-2 rounded px-3 py-1.5 text-left text-sm hover:bg-[var(--hover)]" onClick={()=>{onToggleLabel?.(menu.email.id, l.id, !assigned);}}><span className="h-2.5 w-2.5 rounded-full" style={{background:l.color}}/><span className="min-w-0 flex-1 truncate">{l.name}</span>{assigned&&<span className="text-[var(--accent)]">✓</span>}</button>; })}
        </>}
        <div className="px-3 py-2 text-xs text-[var(--muted)]">Переместить в папку</div>
        {folders.filter(f=>f.account===menu.email.account && f.name!==menu.email.localFolder && !f.attributes.some(a=>/trash|noselect/i.test(a)) && !/(^|[/.])(trash|deleted|deleted items|корзина|удаленные|удалённые)$/i.test(folderName(f.name))).map(f=><button role="menuitem" key={f.name} className="block w-full truncate rounded px-3 py-2 text-left text-sm hover:bg-[var(--hover)]" onClick={()=>{onMove(menu.email.id,`mailbox:${JSON.stringify([f.account,f.name])}`);setMenu(null);}}>{folderName(f.name)}</button>)}
      </div>}
      <footer className="flex h-9 shrink-0 items-center border-t border-[var(--border)] px-4 text-[11px] text-[var(--muted)]">
        <span>{emails.length} {pagination?"загружено":"писем"}</span>
        {pagination?.loading && <span className="ml-auto" role="status">Загрузка…</span>}
        {pagination?.error && <button title={pagination.error} className="ml-auto underline" onClick={pagination.loadMore}>Повторить загрузку</button>}
        {pagination?.hasMore && !pagination.loading && !pagination.error && <button className="ml-auto underline" onClick={pagination.loadMore}>Ещё письма</button>}
      </footer>
    </section>
  );
}