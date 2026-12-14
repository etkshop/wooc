"use client";

import { useState, useEffect } from "react";
import {
  Star,
  Inbox,
  Send,
  Trash2,
  ShieldAlert,
  Settings,
  SquarePen,
  FileText,
  Archive,
  ChevronDown,
  Mail,
  Command,
} from "lucide-react";

export type Folder =
  | "inbox"
  | "sent"
  | "drafts"
  | "archive"
  | "trash"
  | "spam"
  | `imap:${string}`;

export interface RemoteFolder { name: string; delimiter: string | null; attributes: string[] }

interface SidebarProps {
  activeFolder: Folder;
  onFolderChange: (folder: Folder) => void;
  onSettings: () => void;
  onCompose: () => void;
  account: string;
  connected: boolean;
  unreadCount: number;
  remoteFolders?: RemoteFolder[];
}

const folders = [
  { id: "inbox", label: "Входящие", icon: Inbox },
  { id: "sent", label: "Отправленные", icon: Send },
  { id: "drafts", label: "Черновики", icon: FileText },
  { id: "archive", label: "Архив", icon: Archive },
  { id: "trash", label: "Удалённые", icon: Trash2 },
  { id: "spam", label: "Спам", icon: ShieldAlert },
] as const;

export default function Sidebar({
  activeFolder,
  onFolderChange,
  onSettings,
  onCompose,
  account,
  connected,
  unreadCount,
  remoteFolders = [],
}: SidebarProps) {
  const [favorites, setFavorites] = useState<string[]>([]);
  useEffect(() => {
    try { const saved = JSON.parse(localStorage.getItem("imap-favorites:" + account) || "[]"); setFavorites(Array.isArray(saved) ? saved.filter(v => typeof v === "string") : []); } catch { setFavorites([]); }
  }, [account]);
  function toggle(name: string) {
    const next = favorites.includes(name) ? favorites.filter(f => f !== name) : [...favorites, name];
    setFavorites(next);
    try { localStorage.setItem("imap-favorites:" + account, JSON.stringify(next)); } catch {}
  }
  type Node = { label: string; folder?: RemoteFolder; children: Map<string, Node> };
  const root: Node = {label:"", children:new Map()};
  for (const f of remoteFolders) {
    if (f.name.toUpperCase() === "INBOX") continue;
    let node = root;
    for (const part of f.delimiter ? f.name.split(f.delimiter) : [f.name]) {
      if (!node.children.has(part)) node.children.set(part, {label:part, children:new Map()});
      node = node.children.get(part)!;
    }
    node.folder = f;
  }
  function row(f: RemoteFolder, label: string) {
    return <div key={f.name} className="flex min-w-0 items-center gap-1">
      <button disabled={f.attributes.some(a => /noselect/i.test(a))} title={f.name} onClick={() => onFolderChange(`imap:${f.name}`)} className={`min-w-0 flex-1 truncate rounded px-2 py-2 text-left text-xs ${activeFolder === `imap:${f.name}` ? "bg-blue-500/15 text-blue-300" : "text-zinc-400 hover:bg-white/5"}`}>{label}</button>
      <button aria-label="Избранное" onClick={() => toggle(f.name)} className="p-1 text-zinc-500 hover:text-amber-400"><Star size={13} fill={favorites.includes(f.name) ? "currentColor" : "none"}/></button>
    </div>;
  }
  function tree(node: Node, key: string): React.ReactNode {
    if (!node.children.size) return node.folder ? row(node.folder,node.label) : null;
    return <details key={key} className="pl-2"><summary className="cursor-pointer py-1 text-xs text-zinc-400">{node.label}</summary>{node.folder && row(node.folder,"Открыть папку")}{Array.from(node.children.entries()).map(([k,v]) => tree(v,key+"/"+k))}</details>;
  }
  return (
    <aside className="flex h-full min-w-0 flex-col bg-[#15161b]">
      {/* Логотип */}
      <div className="flex h-16 shrink-0 items-center gap-3 px-5">
        <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-[#5271ff]">
          <Mail size={20} className="text-white" />
        </div>

        <span className="truncate text-base font-semibold tracking-tight">
          Barabachka
        </span>
      </div>

      {/* Аккаунт */}
      <button
        onClick={onSettings}
        className="mx-3 flex items-center gap-2 rounded-lg border border-[#2b2d36] bg-[#1d1e25] px-3 py-3 text-left hover:bg-[#25262e]"
      >
        <span
          className={`h-2 w-2 shrink-0 rounded-full ${
            connected ? "bg-emerald-400" : "bg-zinc-500"
          }`}
        />

        <span className="min-w-0 flex-1 truncate text-xs text-zinc-300">
          {account || "Подключить почту"}
        </span>

        <ChevronDown
          size={14}
          className="shrink-0 text-zinc-500"
        />
      </button>

      {/* Написать */}
      <div className="px-3 py-5">
        <button
          onClick={onCompose}
          disabled={!connected}
          className="flex w-full items-center justify-center gap-2 rounded-lg bg-[#5271ff] px-3 py-3 font-medium text-white transition-colors hover:bg-[#6480ff]"
        >
          <SquarePen size={17} />
          <span className="truncate">Написать</span>
        </button>
      </div>

      <div className="px-5 pb-3 text-[10px] font-semibold uppercase tracking-[0.16em] text-zinc-500">
        Почта
      </div>

      {/* Папки */}
      <nav className="min-h-0 overflow-y-auto space-y-1 px-3">
        {folders.map(({ id, label, icon: Icon }) => {
          const active = activeFolder === id;

          return (
            <button
              key={id}
              onClick={() => onFolderChange(id)}
              className={`flex h-10 w-full items-center gap-3 rounded-lg px-3 text-left transition-colors ${
                active
                  ? "bg-[#5271ff]/15 text-[#91a4ff]"
                  : "text-zinc-400 hover:bg-white/5 hover:text-zinc-200"
              }`}
            >
              <Icon size={17} className="shrink-0" />

              <span className="min-w-0 flex-1 truncate">
                {label}
              </span>

              {id === "inbox" && unreadCount > 0 && (
                <span className="text-xs tabular-nums">
                  {unreadCount}
                </span>
              )}
            </button>
          );
        })}
        {favorites.length > 0 && <div className="mt-4"><div className="px-2 text-xs text-zinc-500">Избранное</div>{remoteFolders.filter(f => favorites.includes(f.name)).map(f => row(f,f.name))}</div>}
        <details className="mt-4" open><summary className="cursor-pointer px-2 py-2 text-xs text-zinc-500">Папки сервера</summary>{Array.from(root.children.entries()).map(([k,v]) => tree(v,k))}</details>
      </nav>

      {/* Нижняя навигация */}
      <div className="mt-auto border-t border-[#2b2d36] p-3">
        <button
          onClick={onSettings}
          className="flex h-10 w-full items-center gap-3 rounded-lg px-3 text-zinc-400 hover:bg-white/5 hover:text-white"
        >
          <Settings size={17} />
          <span className="truncate">Настройки</span>
        </button>

        <div className="mt-3 flex items-center gap-2 px-3 text-[11px] text-zinc-600">
          <Command size={12} />
          <span className="truncate">Keyboard-first mail</span>
        </div>
      </div>
    </aside>
  );
}