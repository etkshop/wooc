"use client";
import type { MailControlMarker } from "../workManagerScope";

import { useState, useEffect, useLayoutEffect, useRef, useMemo, memo, useCallback } from "react";
import { Search, Reply, Star, Inbox, Paperclip, Mail, FolderInput, X, AlertCircle, Clock, Trash2, Building2, UserRound, FileText } from "lucide-react";
import { folderDisplayName, folderName } from "./folderNames";
import {compactMailDate,managerLabelIsRedundant} from "../mailPresentation";
import {hasMailDragStarted,type MailPointerDrag} from "../mailDrag";
import type { Folder, RemoteFolder } from "./Sidebar";
import AdvancedSearch from "./AdvancedSearch";
import type { Label, SearchFilters } from "./workspaceTypes";
import { isUrgentLabel } from "./workspaceTypes";
import { searchSourceLabel, searchSourceEmail, type SearchDocumentSource } from "../searchSources";
export type { SearchDocumentSource };

export interface AttachmentInfo { id: number | null; filename: string; mime_type: string; size: number; section: string | null; stored: boolean }

const EMPTY_LABELS: Label[] = [];
const noopCheck = () => {};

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
  bodyPending?: boolean;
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
  urgent: "Срочно",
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
  outsidePageId?: number | null;
  revealKey?: number;
  search: string;
  onSearch: (value: string) => void;
  onSelect: (email: Email) => void;
  onStar: (id: number) => void;
  onUnread: (id: number) => void;
  filters?: SearchFilters;
  onFiltersChange?: (next: SearchFilters) => void;
  labels?: Label[];
  mailLabels?: Record<number, Label[]>;
  mailManagers?: Record<number, string>;
  controlMarkers?: Record<number,MailControlMarker>;
  onOpenControlCase?: (caseKey:string)=>void;
  managerColors?: Record<string, string>;
  onToggleLabel?: (mailId: number, labelId: number, add: boolean) => void;
  accounts?: { login: string; key: string }[];
  searchNotice?: string;
  activeLabel?: Label | null;
  onClearLabel?: () => void;
  selectedIds?: number[];
  onCheck?: (id: number, checked: boolean) => void;
  onOpenRules?: () => void;
  onUrgent?: (email: Email) => void;
  searchHistory?: string[];
  onOpenAiSearch?: () => void;
  onSearchSubmit?: (query: string) => void;
  onHistorySelect?: (query: string) => void;
  onHistoryRemove?: (query: string) => void;
  onHistoryClear?: () => void;
  freshIds?: ReadonlySet<number>;
  onHighlightEnd?: (id: number) => void;
  crmHits?: {orgs:{id:number;inn:string;name:string|null;city?:string|null;region?:string|null}[];contacts:{id:number;email:string;name:string|null;position?:string|null;organization?:string|null}[]};
  documentSources?: SearchDocumentSource[];
  onOpenCrm?: (target?:{tab:"orgs"|"contacts";id?:number})=>void;
  onCrmContact?: (email:string)=>void;
}

type RowActions=Pick<EmailListProps,"onSelect"|"onStar"|"onUnread"|"onMove"|"onUrgent">;
const syncLabels:Record<string,string>={
 queued:"В очереди",dispatch:"Синхронизация",verify:"Сверка",review:"Проверьте перемещение",
 sending:"Отправляется",uncertain:"Отправка не подтверждена",accepted:"Отправлено",append_pending:"Сохранение копии",synced:"Отправлено",
};
const managerAvatarColors: Record<string,string> = {
  "шевченко": "#2563eb",
  "лиля и света": "#16a34a",
  "олеся": "#ea580c",
  "общие": "#a855f7",
};
export const managerColorKey=(name:string)=>name.trim().toLowerCase().replace(/\s+/g," ");
// Responsible-manager badges are projections of CRM, not independent mail labels.
export const isManagerLabel=(label:Pick<Label,"name">)=>/^ответственный\s*:/i.test(label.name.trim());
export function managerAvatarColor(manager?:string,colors:Record<string,string>={}):string {
  const name=manager?managerColorKey(manager):"";
  if(!name)return "#94a3b8";
  if(/^#[0-9a-f]{6}$/i.test(colors[name]??""))return colors[name];
  if(managerAvatarColors[name])return managerAvatarColors[name];
  const palette=["#2563eb","#16a34a","#ea580c","#a855f7","#db2777","#0891b2"];
  let hash=0;
  for(const char of name)hash=(Math.imul(hash,31)+char.charCodeAt(0))>>>0;
  return palette[hash%palette.length];
}

const MailRow=memo(function MailRow({email,selected,searching,top,height,actions,pointerDrag,setMenu,labels,manager,managerFolder,avatarColor,checked,onCheck,fresh,onHighlightEnd,controlMarker,onOpenControlCase}:{email:Email;selected:boolean;searching:boolean;top:number;height:number;actions:RowActions;pointerDrag:React.RefObject<MailPointerDrag|null>;setMenu:React.Dispatch<React.SetStateAction<{email:Email;x:number;y:number}|null>>;labels:Label[];manager?:string;managerFolder?:string;controlMarker?:MailControlMarker;onOpenControlCase?:(caseKey:string)=>void;avatarColor:string;checked:boolean;onCheck:(id:number,checked:boolean)=>void;fresh:boolean;onHighlightEnd:(id:number)=>void}){
  const onSelect=useCallback((email:Email)=>actions.onSelect(email),[actions]);
  const {onStar,onUnread,onUrgent}=actions;
  const urgent=labels.some(isUrgentLabel);
  const showManager=!!manager&&!managerLabelIsRedundant(manager,managerFolder,searching);
  return (
                  <div
                    
                    style={{position:"absolute",top:top,height:height,left:0,right:0,overflow:"hidden"}}
                    draggable={false}
                    onPointerDown={e=>{
                      if(e.button!==0||!e.isPrimary||e.pointerType==="touch"||!email.remote||(e.target instanceof Element&&e.target.closest("button,input,select,textarea,a,label")))return;
                      // Do not cancel a normal pointerdown: focus and click must work naturally.
                      pointerDrag.current={id:email.id,account:email.account,pointerId:e.pointerId,x:e.clientX,y:e.clientY,active:false,subject:email.subject};
                    }}
                    onDragStart={e=>e.preventDefault()}
                    onContextMenu={e=>{if(!email.remote)return;e.preventDefault();setMenu({email,x:Math.max(0,Math.min(e.clientX,window.innerWidth-260)),y:Math.max(0,Math.min(e.clientY,window.innerHeight-340))});}}
                    role="button"
                    aria-current={selected?"true":undefined}
                    tabIndex={0}
                    onClick={() => onSelect(email)}
                    onKeyDown={(e) => {
                      if (
                        e.target === e.currentTarget &&
                        (e.key === "Enter" || e.key === " ")
                      ) {
                        e.preventDefault();
                        onSelect(email);
                      }
                    }}
                    onAnimationEnd={()=>{if(fresh)onHighlightEnd(email.id);}}
                    className={`email-row group relative flex select-none cursor-pointer gap-2 border-b border-[var(--border)] px-3 py-1 ${
                      fresh ? "email-row-new" : ""
                    } ${
                      selected
                        ? "bg-[var(--selected)]"
                        : "hover:bg-[var(--hover)]"
                    }`}
                  >
                    {selected && (
                      <div className="absolute inset-y-0 left-0 w-0.5 bg-[var(--accent)]" />
                    )}

                    <input type="checkbox" checked={checked} onChange={e=>onCheck(email.id,e.target.checked)} onClick={e=>e.stopPropagation()} aria-label={"Выбрать письмо: "+email.subject} className={`mt-1 h-3.5 w-3.5 shrink-0 self-start accent-[var(--accent)] ${checked?"":"opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"}`}/>
                    <div
                      className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[11px] font-semibold text-white"
                      style={{ backgroundColor: avatarColor }}
                      title={manager?`Ответственный: ${manager}`:"Ответственный не определён"}
                      aria-label={manager?`Ответственный: ${manager}`:"Ответственный не определён"}
                    >
                      {email.avatar}
                    </div>

                    <div className="min-w-0 flex-1">
                      <div className="flex h-[18px] min-w-0 items-center gap-1.5">
                        {email.unread && (
                          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--accent)]" />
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

                        {urgent&&<span title="Срочное письмо" aria-label="Срочное письмо" className="shrink-0 text-[var(--error)]"><AlertCircle size={13}/></span>}
                        <span title={email.date} className="shrink-0 text-[11px] tabular-nums text-[var(--muted)]">
                          {compactMailDate(email.date,email.group)}
                        </span>
                      </div>

                      <div className="mt-0.5 flex h-5 min-w-0 items-center gap-1.5">{controlMarker&&onOpenControlCase&&<button type="button" className={`shrink-0 rounded p-0.5 hover:bg-[var(--hover)] ${controlMarker.level==="high"?"text-[var(--error)]":"text-[var(--warning)]"}`} title={`Требует внимания: ${controlMarker.title}${controlMarker.count>1?` · вопросов: ${controlMarker.count}`:""}`} aria-label={`Открыть контроль: ${controlMarker.title}`} onClick={e=>{e.stopPropagation();onOpenControlCase(controlMarker.caseKey);}} onKeyDown={e=>e.stopPropagation()}><Clock size={13}/></button>}{email.answered&&<span title="На письме отвечено" aria-label="На письме отвечено" className="shrink-0 text-[var(--muted)]"><Reply size={13}/></span>}
                        <span
                          className={`min-w-0 flex-1 truncate text-[13px] ${
                            email.unread
                              ? "font-semibold text-[var(--text)]"
                              : "text-[var(--text)]"
                          }`}
                        >
                          {email.syncStatus&&<span role="status" className="mr-2 text-xs text-[var(--muted)]">{email.outgoingId&&email.syncStatus==="queued"?"Отправляется":syncLabels[email.syncStatus]}</span>}{email.subject}
                        </span>

                        {email.attachment&&<span title="Есть вложения" aria-label="Есть вложения" className="shrink-0 text-[var(--muted)]"><Paperclip size={14}/></span>}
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
                          className={`flex h-5 w-5 shrink-0 items-center justify-center rounded transition-colors ${
                            email.starred
                              ? "text-[var(--warning)]"
                              : "text-[var(--muted)] hover:text-[var(--warning)]"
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
                        </button>
                      </div>
                      <div className="relative mt-0.5 flex h-5 min-w-0 items-center gap-1">
                        <div className="flex min-w-0 flex-1 items-center gap-1 overflow-hidden group-hover:pr-[72px] group-focus-within:pr-[72px]">
                        {!showManager&&!labels.some(l=>!isManagerLabel(l))&&email.preview&&<span className="min-w-0 flex-1 truncate text-[11px] text-[var(--muted)]">{email.preview}</span>}
                        {showManager&&<span title={`Ответственный: ${manager}`} className="flex h-4 max-w-24 shrink-0 items-center gap-1 rounded-full bg-[var(--selected)] px-1.5 text-[10px] font-medium text-[var(--text)]"><span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{backgroundColor:avatarColor}}/><span className="truncate">{manager}</span></span>}
                        {labels.filter(l=>!isManagerLabel(l)).slice(0, showManager?1:2).map(l => (
                          <span key={l.id} title={l.name} className="flex h-4 max-w-20 shrink-0 items-center gap-1 rounded-full bg-[var(--selected)] px-1.5 text-[10px] font-medium text-[var(--text)]">
                            <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ backgroundColor: l.color }} />
                            <span className="truncate">{l.name}</span>
                          </span>
                        ))}
                        {labels.filter(l=>!isManagerLabel(l)).length>(showManager?1:2)&&<span className="shrink-0 text-[10px] text-[var(--muted)]" title={labels.filter(l=>!isManagerLabel(l)).slice(showManager?1:2).map(l=>l.name).join(", ")}>+{labels.filter(l=>!isManagerLabel(l)).length-(showManager?1:2)}</span>}

                        </div>
                        <div className="absolute right-0 flex items-center gap-0.5">
                          <div className="flex items-center gap-0.5 opacity-0 pointer-events-none group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto">
                        {email.remote&&<div className="flex shrink-0 items-center justify-end gap-0.5">
                          <button title="Отметить непрочитанным" aria-label="Отметить непрочитанным" className="flex h-5 w-5 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={e=>{e.stopPropagation();onUnread(email.id);}}><Mail size={15}/></button>
                          <button title="Переместить в папку" aria-label="Переместить в папку" className="flex h-5 w-5 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={e=>{e.stopPropagation();const rect=e.currentTarget.getBoundingClientRect();setMenu({email,x:Math.max(0,Math.min(rect.left,window.innerWidth-260)),y:Math.max(0,Math.min(rect.bottom,window.innerHeight-340))});}}><FolderInput size={15}/></button>
                        </div>}
                        {onUrgent && (
                          <button
                            type="button"
                            title="Срочно"
                            aria-label={urgent ? "Снять срочность" : "Отметить срочным"}
                            aria-pressed={urgent}
                            onClick={(e) => {
                              e.stopPropagation();
                              onUrgent(email);
                            }}
                            className={`flex h-5 w-5 shrink-0 items-center justify-center rounded transition-colors ${
                              urgent
                                ? "text-[var(--error)]"
                                : "text-[var(--muted)] opacity-0 pointer-events-none hover:text-[var(--error)] group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto"
                            }`}
                          >
                            <AlertCircle size={15} />
                          </button>
                        )}

                          </div>
                        </div>
                      </div>
                      {searching&&<p className="h-4 truncate text-[11px] leading-4 text-[var(--accent)]" title={`${email.account??""} · ${email.remote?folderDisplayName(email.remote.folder):folderTitles[email.folder]??email.folder}`}>{email.account?email.account+" · ":""}{email.remote?folderDisplayName(email.remote.folder):folderTitles[email.folder]??email.folder}</p>}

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
  outsidePageId,
  revealKey,
  search,
  onSearch,
  onSelect,
  onStar,
  onUnread,
  filters,
  onFiltersChange,
  labels = [],
  mailLabels = {},
  mailManagers = {},
  controlMarkers = {},
  onOpenControlCase,
  managerColors = {},
  onToggleLabel,
  accounts = [],
  searchNotice,
  activeLabel,
  onClearLabel,
  selectedIds = [],
  onCheck,
  onOpenRules,
  onUrgent,
  searchHistory = [],
  onOpenAiSearch,
  onSearchSubmit,
  onHistorySelect,
  onHistoryRemove,
  onHistoryClear,
  freshIds = new Set<number>(),
  onHighlightEnd,
  crmHits,
  documentSources = [],
  onOpenCrm,
  onCrmContact,
}: EmailListProps) {
  const actionsRef=useRef<RowActions>({onSelect,onStar,onUnread,onMove,onUrgent});
  actionsRef.current={onSelect,onStar,onUnread,onMove,onUrgent};
  const stableActions=useMemo<RowActions>(()=>({onSelect:e=>actionsRef.current.onSelect(e),onStar:id=>actionsRef.current.onStar(id),onUnread:id=>actionsRef.current.onUnread(id),onMove:(id,f)=>actionsRef.current.onMove(id,f),onUrgent:e=>actionsRef.current.onUrgent?.(e)}),[]);
  const filtering = !!search.trim() || !!filters && [filters.query,filters.subject,filters.sender,filters.recipient,filters.body,filters.attachmentName,filters.attachmentType,filters.folder].some(v=>!!v?.trim()) || !!filters?.account || !!filters?.labels?.length || filters?.hasAttachment != null || filters?.unread != null || filters?.starred != null || !!filters?.dateFrom || !!filters?.dateTo;
  const [menu,setMenu]=useState<{email:Email;x:number;y:number}|null>(null);
  const [searchFocused,setSearchFocused]=useState(false);
  const clearFresh=useCallback((id:number)=>onHighlightEnd?.(id),[onHighlightEnd]);
  useEffect(()=>{const close=()=>setMenu(null);const key=(e:KeyboardEvent)=>{if(e.key==="Escape")close();};window.addEventListener("click",close);window.addEventListener("keydown",key);return()=>{window.removeEventListener("click",close);window.removeEventListener("keydown",key);};},[]);
  const pointerDrag=useRef<MailPointerDrag|null>(null);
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
    const clear=(updateGhost=true)=>{
      if(pointerDrag.current?.active)document.body.classList.remove("barabachka-dragging");
      highlighted?.classList.remove("drop-target-active");highlighted=null;pointerDrag.current=null;
      if(updateGhost)setGhost(null);
    };
    const cancel=()=>{
      if(pointerDrag.current?.active)suppressClick.current=true;
      clear();
    };
    // A real new press always belongs to a new gesture. A drag-generated click
    // is suppressed once, never with a timer that might eat the next click.
    const beginGesture=(e:PointerEvent)=>{
      if(!e.isPrimary||e.button!==0)return;
      if(pointerDrag.current)clear();
      suppressClick.current=false;
    };
    const move=(e:PointerEvent)=>{
      const d=pointerDrag.current;if(!d||d.pointerId!==e.pointerId)return;
      if(!(e.buttons&1)){cancel();return;}
      if(!d.active){
        if(!hasMailDragStarted(d,{x:e.clientX,y:e.clientY}))return;
        d.active=true;
        document.body.classList.add("barabachka-dragging");
        window.getSelection()?.removeAllRanges();
      }
      e.preventDefault();
      const el=targetAt(e.clientX,e.clientY,d);
      if(highlighted!==el){highlighted?.classList.remove("drop-target-active");el?.classList.add("drop-target-active");highlighted=el;}
      setGhost({x:e.clientX,y:e.clientY,subject:d.subject,valid:!!el});
    };
    const up=(e:PointerEvent)=>{
      const d=pointerDrag.current;if(!d||d.pointerId!==e.pointerId)return;
      const target=d.active&&e.button===0?targetAt(e.clientX,e.clientY,d)?.dataset.mailDropTarget:undefined;
      if(d.active)suppressClick.current=true;
      clear();
      if(target)stableActions.onMove(d.id,target as Folder);
    };
    const cancelPointer=(e:PointerEvent)=>{if(pointerDrag.current?.pointerId===e.pointerId)cancel();};
    const click=(e:MouseEvent)=>{
      if(!suppressClick.current||e.detail===0)return;
      suppressClick.current=false;e.preventDefault();e.stopImmediatePropagation();
    };
    const key=(e:KeyboardEvent)=>{
      if(e.key==="Escape"&&pointerDrag.current){if(pointerDrag.current.active){e.preventDefault();e.stopImmediatePropagation();}cancel();}
    };
    const blockSelection=(e:Event)=>{if(pointerDrag.current?.active)e.preventDefault();};
    document.addEventListener("selectstart",blockSelection);
    window.addEventListener("pointerdown",beginGesture,true);
    window.addEventListener("pointermove",move,{passive:false});
    window.addEventListener("pointerup",up);
    window.addEventListener("pointercancel",cancelPointer);
    window.addEventListener("blur",cancel);
    window.addEventListener("click",click,true);
    window.addEventListener("keydown",key,true);
    return()=>{
      clear(false);suppressClick.current=false;
      document.removeEventListener("selectstart",blockSelection);
      window.removeEventListener("pointerdown",beginGesture,true);
      window.removeEventListener("pointermove",move);
      window.removeEventListener("pointerup",up);
      window.removeEventListener("pointercancel",cancelPointer);
      window.removeEventListener("blur",cancel);
      window.removeEventListener("click",click,true);
      window.removeEventListener("keydown",key,true);
    };
  },[stableActions]);
  const searching = filtering || folder === "urgent";
  const managerFolder=useMemo(()=>{
    if(!folder.startsWith("mailbox:"))return undefined;
    try{const [login,name]=JSON.parse(folder.slice(8)) as [string,string];const info=folders.find(f=>f.account===login&&f.name===name);return folderDisplayName(name,info?.attributes??[],info?.delimiter??null);}catch{return undefined;}
  },[folder,folders]);
  const crmOrgHits = crmHits?.orgs ?? [];
  const crmContactHits = crmHits?.contacts ?? [];
  const hasCrmHits = crmOrgHits.length > 0 || crmContactHits.length > 0;
  const viewport=useRef<HTMLDivElement>(null);
  const [scrollTop,setScrollTop]=useState(0);
  const [viewportHeight,setViewportHeight]=useState(600);
  const scrollFrame=useRef<number|null>(null);
  const handleViewportScroll=useCallback((e:React.UIEvent<HTMLDivElement>)=>{
    if(scrollFrame.current!==null)return;
    scrollFrame.current=requestAnimationFrame(()=>{
      scrollFrame.current=null;
      const el=viewport.current;
      if(el)setScrollTop(old=>old===el.scrollTop?old:el.scrollTop);
    });
  },[]);
  useEffect(()=>()=>{if(scrollFrame.current!==null)cancelAnimationFrame(scrollFrame.current);},[]);
  const rowHeight=searching?88:72;
  const rows=useMemo(()=>{
    const result:({kind:"group";name:string;top:number;height:number}|{kind:"email";email:Email;top:number;height:number})[]=[];
    let top=0;
    const outside=outsidePageId==null?undefined:emails.find(e=>e.id===outsidePageId);
    if(outside){
      result.push({kind:"group",name:"Открытое письмо · вне загруженной страницы",top,height:30});top+=30;
      result.push({kind:"email",email:outside,top,height:rowHeight});top+=rowHeight;
    }
    for(const group of ["Сегодня","Вчера","На этой неделе","Ранее"]){
      const items=emails.filter(e=>e.group===group&&e.id!==outside?.id);
      if(!items.length)continue;
      result.push({kind:"group",name:group,top,height:30});top+=30;
      for(const email of items){result.push({kind:"email",email,top,height:rowHeight});top+=rowHeight;}
    }
    return {items:result,height:top};
  },[emails,rowHeight,outsidePageId]);
  useEffect(()=>{
    const el=viewport.current;if(!el)return;
    const observer=new ResizeObserver(()=>setViewportHeight(el.clientHeight));
    observer.observe(el);setViewportHeight(el.clientHeight);
    return()=>observer.disconnect();
  },[]);
  useLayoutEffect(()=>{if(viewport.current)viewport.current.scrollTop=0;setScrollTop(0);},[folder,searching]);
  const pendingReveal=useRef(false);
  useLayoutEffect(()=>{pendingReveal.current=selectedId!==null;},[selectedId,folder,searching,revealKey,outsidePageId]);
  useLayoutEffect(()=>{
    const el=viewport.current;if(!el||selectedId===null||!pendingReveal.current)return;
    const row=rows.items.find(r=>r.kind==="email"&&r.email.id===selectedId);
    if(!row||el.clientHeight===0||el.clientWidth===0)return;
    if(row.top<el.scrollTop)el.scrollTop=row.top;
    else if(row.top+row.height>el.scrollTop+el.clientHeight)el.scrollTop=Math.max(0,row.top-(el.clientHeight-row.height)/2);
    setScrollTop(el.scrollTop);
    if(row.top>=el.scrollTop&&row.top+row.height<=el.scrollTop+el.clientHeight)pendingReveal.current=false;
  },[selectedId,folder,searching,revealKey,outsidePageId,rows,viewportHeight]);
  useEffect(()=>{
    if(!pagination?.hasMore||pagination.loading||pagination.error||viewportHeight<=0||!viewport.current?.clientWidth)return;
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
      <header className="flex h-11 shrink-0 items-center justify-between gap-2 border-b border-[var(--border)] px-3">
        <h1 className="min-w-0 flex-1 truncate text-sm font-semibold">
          {folder === "urgent" ? "Срочно" : searching ? "Результаты поиска" : folderTitles[folder] ?? (folder.startsWith("mailbox:") ? (()=>{const [login,name]=JSON.parse(folder.slice(8)) as [string,string];const delimiter=folders.find(f=>f.account===login && f.name===name)?.delimiter;const info=folders.find(f=>f.account===login&&f.name===name);return folderDisplayName(name,info?.attributes??[],info?.delimiter??delimiter);})() : folder.startsWith("account:") ? "Входящие" : folderName(folder.slice(5)))}
        </h1>

        {selectedIds.length>0&&<span className="mr-2 flex items-center gap-2 text-[11px] text-[var(--accent)]">Выбрано: {selectedIds.length}{onOpenRules&&<button type="button" onClick={onOpenRules} className="rounded border border-[var(--border)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)] hover:bg-[var(--hover)]">Правила…</button>}</span>}
        <span title={pagination?"Количество загруженных писем, не весь архив":"Количество писем в списке"} className="shrink-0 text-[11px] tabular-nums text-[var(--muted)]">{emails.length}</span>
      </header>

      {/* Поиск */}
      <div className="shrink-0 border-b border-[var(--border)] px-3 py-2">
        <div
          className="relative"
          onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setSearchFocused(false); }}
        >
          <div className="flex items-center gap-2 rounded-md border border-[var(--border)] bg-[var(--input)] px-3">
            <Search size={16} className="shrink-0 text-[var(--muted)]" />

            <input
              id="mail-search"
              value={search}
              onFocus={() => setSearchFocused(true)}
              onChange={(e) => onSearch(e.target.value)}
              onKeyDown={(e)=>{
                if(e.key==="Enter"){e.preventDefault();const q=search.trim();if(q){onSearchSubmit?.(q);}return;}
                if(e.key==="Escape"){e.preventDefault();e.stopPropagation();if(search){onSearch("");}else{(e.currentTarget as HTMLInputElement).blur();}}
              }}
              placeholder="Номер счёта, клиент, организация…"
              aria-label="Поиск по почте"
              className="h-8 min-w-0 flex-1 bg-transparent text-sm placeholder:text-[var(--muted)]"
            />

            {search&&<button type="button" onClick={()=>onSearch("")} title="Очистить запрос" aria-label="Очистить запрос" className="rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)]"><X size={13}/></button>}{onOpenAiSearch&&<button type="button" onClick={onOpenAiSearch} title="Глобальный поиск" aria-label="Открыть глобальный поиск" className="shrink-0 rounded px-1 py-0.5 text-[10px] font-medium text-[var(--accent)] hover:bg-[var(--hover)]">Везде</button>}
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
          {searchFocused && !search.trim() && searchHistory.length > 0 && (
            <div className="absolute left-0 right-0 top-full z-40 mt-1 rounded-md border border-[var(--border)] bg-[var(--surface)] p-1.5 shadow-[var(--elevation)]">
              <div className="flex items-center gap-2 px-1.5 pb-1 text-[11px] text-[var(--muted)]">
                <Clock size={12} />
                <span className="flex-1">История поиска</span>
                {onHistoryClear && <button type="button" className="underline hover:text-[var(--text)]" onClick={onHistoryClear}>Очистить</button>}
              </div>
              <div role="list" className="max-h-64 overflow-y-auto">
                {searchHistory.map(item => (
                  <div key={item} role="listitem" className="group flex items-center gap-1 rounded hover:bg-[var(--hover)]">
                    <button
                      type="button"
                      className="min-w-0 flex-1 truncate px-1.5 py-1 text-left text-xs text-[var(--text)]"
                      title={"Найти снова: " + item}
                      onClick={() => { if (onHistorySelect) onHistorySelect(item); else onSearch(item); setSearchFocused(false); }}
                    >
                      {item}
                    </button>
                    {onHistoryRemove && (
                      <button
                        type="button"
                        aria-label={"Удалить из истории: " + item}
                        title="Удалить из истории"
                        className="rounded p-1 text-[var(--muted)] hover:text-[var(--text)]"
                        onClick={() => onHistoryRemove(item)}
                      >
                        <X size={11} />
                      </button>
                    )}
                  </div>
                ))}
              </div>
              {onHistoryClear && <button type="button" className="mt-1 flex w-full items-center justify-center gap-1 rounded px-1.5 py-1 text-[11px] text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]" onClick={onHistoryClear}><Trash2 size={11}/>Очистить историю</button>}
            </div>
          )}
        </div>
        {filters && onFiltersChange && (()=>{
          const chips:{key:string;label:string;clear:()=>void}[]=[];
          const addText=(key:keyof SearchFilters,title:string)=>{const v=filters[key];if(typeof v==="string"&&v.trim())chips.push({key,label:title+": "+v,clear:()=>onFiltersChange({...filters,[key]:""})});};
          addText("query","Текст и вложения");addText("subject","Тема");addText("sender","От");addText("recipient","Кому");addText("body","Текст письма");addText("attachmentName","Вложение");addText("attachmentType","Тип");addText("folder","Папка");
          if(filters.hasAttachment!==null&&filters.hasAttachment!==undefined)chips.push({key:"hasAttachment",label:filters.hasAttachment?"С вложением":"Без вложений",clear:()=>onFiltersChange({...filters,hasAttachment:null})});
          if(filters.unread!==null&&filters.unread!==undefined)chips.push({key:"unread",label:filters.unread?"Непрочитанные":"Прочитанные",clear:()=>onFiltersChange({...filters,unread:null})});
          if(filters.starred!==null&&filters.starred!==undefined)chips.push({key:"starred",label:filters.starred?"Важные":"Обычные",clear:()=>onFiltersChange({...filters,starred:null})});
          if(filters.account)chips.push({key:"account",label:"Аккаунт: "+(accounts.find(a=>a.key===filters.account)?.login??"выбран"),clear:()=>onFiltersChange({...filters,account:null})});
          if(filters.dateFrom)chips.push({key:"dateFrom",label:"С "+new Date(filters.dateFrom*1000).toLocaleDateString("ru-RU"),clear:()=>onFiltersChange({...filters,dateFrom:null})});
          if(filters.dateTo)chips.push({key:"dateTo",label:"По "+new Date(filters.dateTo*1000).toLocaleDateString("ru-RU"),clear:()=>onFiltersChange({...filters,dateTo:null})});
          for(const id of filters.labels??[]){const l=labels.find(x=>x.id===id);chips.push({key:"label-"+id,label:"Метка: "+(l?.name??id),clear:()=>onFiltersChange({...filters,labels:(filters.labels??[]).filter(v=>v!==id)})});}
          if(!chips.length)return null;
          return <div className="mt-1.5 flex flex-wrap items-center gap-1 text-[11px]">
            {chips.map(chip=><span key={chip.key} className="flex max-w-full items-center gap-1 rounded-full border border-[var(--border)] bg-[var(--surface)] px-2 py-0.5 text-[var(--text-secondary)]"><span className="truncate">{chip.label}</span><button type="button" aria-label={"Убрать фильтр "+chip.label} onClick={chip.clear} className="rounded p-0.5 text-[var(--muted)] hover:text-[var(--text)]"><X size={10}/></button></span>)}
            <button type="button" onClick={()=>onFiltersChange({...filters,query:"",subject:"",sender:"",recipient:"",body:"",attachmentName:"",attachmentType:"",hasAttachment:null,dateFrom:null,dateTo:null,account:null,folder:"",labels:[],unread:null,starred:null})} className="text-[var(--muted)] underline hover:text-[var(--text)]">Сбросить</button>
          </div>;
        })()}
        {activeLabel && (
          <div className="mt-1.5 flex items-center gap-1.5 text-[11px]">
            <span className="text-[var(--muted)]">Метка:</span>
            <span className="flex items-center gap-1 rounded-full px-2 py-0.5 text-white" style={{ background: activeLabel.color }}>{activeLabel.name}</span>
            <button type="button" onClick={onClearLabel} className="text-[var(--muted)] underline">сбросить</button>
          </div>
        )}
        {searchNotice && <p role="status" className="mt-1.5 text-[11px] text-[var(--warning)]">{searchNotice}</p>}
      </div>

      {searching && hasCrmHits && (
        <div aria-label="Клиенты CRM" className="shrink-0 border-b border-[var(--border)] bg-[var(--surface)]">
          <div className="flex items-center gap-2 px-3 py-1.5 text-[11px] font-medium text-[var(--muted)]">
            <Building2 size={12}/><span>Клиенты CRM</span>
            {onOpenCrm && <button type="button" onClick={()=>onOpenCrm()} className="ml-auto rounded px-1.5 py-0.5 text-[var(--accent)] hover:bg-[var(--hover)]">Открыть CRM</button>}
          </div>
          <div className="max-h-48 overflow-y-auto">
            {crmOrgHits.map(o=>(
              <button type="button" key={`org-${o.id}`} onClick={()=>onOpenCrm?.({tab:"orgs",id:o.id})} className="flex w-full items-center gap-2 border-t border-[var(--border)] px-3 py-1.5 text-left hover:bg-[var(--hover)]">
                <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[var(--accent-soft,var(--selected))] text-[var(--accent)]"><Building2 size={13}/></span>
                <span className="min-w-0 flex-1"><span className="block truncate text-xs font-medium text-[var(--text)]">{o.name??`ИНН ${o.inn}`}</span><span className="block truncate text-[10px] text-[var(--muted)]">Организация · ИНН {o.inn}{o.city?` · ${o.city}`:""}{o.region?`, ${o.region}`:""}</span></span>
              </button>
            ))}
            {crmContactHits.map(c=>(
              <button type="button" key={`contact-${c.id}`} onClick={()=>{if(onCrmContact)onCrmContact(c.email);else onOpenCrm?.({tab:"contacts",id:c.id});}} className="flex w-full items-center gap-2 border-t border-[var(--border)] px-3 py-1.5 text-left hover:bg-[var(--hover)]">
                <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[var(--selected)] text-[var(--text-secondary)]"><UserRound size={13}/></span>
                <span className="min-w-0 flex-1"><span className="block truncate text-xs font-medium text-[var(--text)]">{c.name??c.email}</span><span className="block truncate text-[10px] text-[var(--muted)]">Контакт · {c.email}{c.position?` · ${c.position}`:""}{c.organization?` · ${c.organization}`:""}</span></span>
              </button>
            ))}
          </div>
        </div>
      )}

      {searching && documentSources.length > 0 && (
        <div aria-label="Источники в документах" className="shrink-0 border-b border-[var(--border)] bg-[var(--surface)]">
          <div className="flex items-center gap-2 px-3 py-1.5 text-[11px] font-medium text-[var(--muted)]">
            <FileText size={12}/><span>Источники в документах</span><span>{documentSources.length}</span>
          </div>
          <div className="max-h-56 overflow-y-auto">
            {documentSources.slice(0, 40).map((source, index) => {
              const target = searchSourceEmail(source, emails, accounts);
              return <button type="button" key={`${source.attachmentId}-${source.kind}-${index}`} disabled={!target} onClick={() => target && onSelect(target)} className="flex w-full items-start gap-2 border-t border-[var(--border)] px-3 py-1.5 text-left hover:bg-[var(--hover)] disabled:cursor-default disabled:hover:bg-transparent">
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-xs font-medium text-[var(--text)]">{source.filename}</span>
                  <span className="block truncate text-[10px] text-[var(--muted)]">{searchSourceLabel(source)}</span>
                  {source.excerpt && <span className="mt-0.5 line-clamp-2 block break-words text-[11px] text-[var(--text-secondary)]">{source.excerpt}</span>}
                </span>
              </button>;
            })}
          </div>
        </div>
      )}

      {/* Письма */}
      <div ref={viewport} onScroll={handleViewportScroll} className="min-h-0 flex-1 overflow-y-auto">
        {emails.length === 0 && !hasCrmHits && documentSources.length === 0 && (
          <div className="flex flex-col items-center gap-3 py-20 text-[var(--muted)]">
            <Inbox size={30} strokeWidth={1.3} />
            <span className="text-sm">{folder === "urgent" ? "Нет срочных писем" : searching ? "Нет результатов" : "Нет писем"}</span>
          </div>
        )}

        <div className="relative" style={{height:rows.height}}>
          {visible.map(row=>{
            if(row.kind==="group")return <div key={row.name} style={{position:"absolute",top:row.top,height:row.height,left:0,right:0}} className="border-b border-[var(--border)] bg-[var(--list)] px-3 py-1.5 text-[11px] font-medium text-[var(--muted)]">{row.name}</div>;
            const email=row.email;
                const selected = selectedId === email.id;

                return <MailRow key={email.outgoingId??email.id} email={email} selected={selected} searching={searching} top={row.top} height={row.height} actions={stableActions} pointerDrag={pointerDrag} setMenu={setMenu} labels={mailLabels[email.id] ?? EMPTY_LABELS} manager={mailManagers[email.id]} managerFolder={managerFolder} controlMarker={controlMarkers[email.id]} onOpenControlCase={onOpenControlCase} avatarColor={managerAvatarColor(mailManagers[email.id],managerColors)} checked={selectedIds.includes(email.id)} onCheck={onCheck ?? noopCheck} fresh={freshIds.has(email.id)} onHighlightEnd={clearFresh}/>;
          })}
        </div>
      </div>

      {ghost && <div style={{left:ghost.x+12,top:ghost.y+12}} className={`pointer-events-none fixed z-[100] max-w-64 truncate rounded-lg border px-3 py-2 text-sm text-[var(--text)] shadow-[var(--elevation)] ${ghost.valid?"border-[var(--accent)] bg-[var(--surface)]":"border-[var(--border-strong)] bg-[var(--surface)]"}`}>{ghost.subject}</div>}
      {menu && <div role="menu" style={{left:menu.x,top:menu.y}} className="fixed z-50 max-h-96 w-64 overflow-auto rounded-lg border border-[var(--border)] bg-[var(--list)] p-1 shadow-xl">
        <button role="menuitem" className="block w-full rounded px-3 py-2 text-left text-sm hover:bg-[var(--hover)]" onClick={()=>{onUnread(menu.email.id);setMenu(null);}}>Отметить непрочитанным</button>
        {labels.length > 0 && <><div className="px-3 py-2 text-xs text-[var(--muted)]">Метки</div>
        {labels.map(l => { const assigned = (mailLabels[menu.email.id] ?? []).some(x => x.id === l.id); return <button role="menuitemcheckbox" aria-checked={assigned} key={l.id} className="flex w-full items-center gap-2 rounded px-3 py-1.5 text-left text-sm hover:bg-[var(--hover)]" onClick={()=>{onToggleLabel?.(menu.email.id, l.id, !assigned);}}><span className="h-2.5 w-2.5 rounded-full" style={{background:l.color}}/><span className="min-w-0 flex-1 truncate">{l.name}</span>{assigned&&<span className="text-[var(--accent)]">✓</span>}</button>; })}
        </>}
        {onOpenRules&&<button role="menuitem" className="block w-full rounded px-3 py-2 text-left text-sm hover:bg-[var(--hover)]" onClick={()=>{setMenu(null);onOpenRules();}}>Правила сортировки…</button>}
        <div className="px-3 py-2 text-xs text-[var(--muted)]">Переместить в папку</div>
        {folders.filter(f=>f.account===menu.email.account && f.name!==menu.email.localFolder && !f.attributes.some(a=>/trash|archive|noselect/i.test(a)) && !/(^|[/.])(trash|deleted|deleted items|archive|archives|корзина|удаленные|удалённые|архив)$/i.test(folderDisplayName(f.name,f.attributes,f.delimiter))).map(f=><button role="menuitem" key={f.name} className="block w-full truncate rounded px-3 py-2 text-left text-sm hover:bg-[var(--hover)]" onClick={()=>{onMove(menu.email.id,`mailbox:${JSON.stringify([f.account,f.name])}`);setMenu(null);}}>{folderDisplayName(f.name,f.attributes,f.delimiter)}</button>)}
      </div>}
      <footer className="flex h-7 shrink-0 items-center border-t border-[var(--border)] px-3 text-[11px] text-[var(--muted)]">
        <span>{emails.length} {pagination?"загружено":"писем"}</span>
        {pagination?.loading && <span className="ml-auto" role="status">Загрузка…</span>}
        {pagination?.error && <button title={pagination.error} className="ml-auto underline" onClick={pagination.loadMore}>Повторить загрузку</button>}
        {pagination?.hasMore && !pagination.loading && !pagination.error && <button className="ml-auto underline" onClick={pagination.loadMore}>Ещё письма</button>}
      </footer>
    </section>
  );
}