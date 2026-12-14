"use client";

import {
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
        <details className="mt-4" open>
          <summary className="cursor-pointer px-3 py-2 text-xs text-zinc-500">Папки сервера</summary>
          {remoteFolders.filter(f => f.name.toUpperCase() !== "INBOX" && !f.attributes.some(a => /noselect/i.test(a))).map(f => (
            <button key={f.name} title={f.name} onClick={() => onFolderChange(`imap:${f.name}`)}
              className="block w-full truncate rounded-lg px-3 py-2 text-left text-xs text-zinc-400 hover:bg-white/5">
              {f.name}
            </button>
          ))}
        </details>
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