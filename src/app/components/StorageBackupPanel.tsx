"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { createLatestRequestGuard } from "../customerProfileRequests";

type BackupEntry = { name: string; path: string; bytes: number; modified_at: number; restorable: boolean };
type BackupStatus = {
  backups: BackupEntry[];
  pending: boolean;
  startup_error: string | null;
  last_restore: {
    restored_at: number;
    rollback: string | null;
    outgoing_held: number;
    moves_held: number;
    rules_disabled: number;
  } | null;
};

const buttonClass = "rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs hover:bg-[var(--hover)] disabled:opacity-50";
function dateLabel(seconds: number) {
  return seconds > 0 ? new Date(seconds * 1000).toLocaleString("ru-RU") : "Дата неизвестна";
}

export default function StorageBackupPanel({ formatBytes, onChanged }: { formatBytes: (bytes: number) => string; onChanged?: () => void }) {
  const [status, setStatus] = useState<BackupStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState<"backup" | "restore" | "cancel" | "delete" | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [deleteConfirm,setDeleteConfirm]=useState<BackupEntry|null>(null);
  const [confirm, setConfirm] = useState<BackupEntry | null>(null);
  const mounted = useRef(false);
  const pendingAction = useRef(false);
  const guard = useRef(createLatestRequestGuard());

  const refresh = useCallback(async () => {
    const request = guard.current.begin();
    setLoading(true);
    try {
      const result = await invoke<BackupStatus>("storage_backup_status");
      if (guard.current.isCurrent(request)) setStatus(result);
    } catch (cause) {
      if (guard.current.isCurrent(request)) setError(String(cause));
    } finally {
      if (guard.current.isCurrent(request)) setLoading(false);
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    void refresh();
    return () => { mounted.current = false; guard.current.cancel(); };
  }, [refresh]);

  const perform = async (action: "backup" | "restore" | "cancel" | "delete", name?: string) => {
    if (pendingAction.current) return;
    pendingAction.current = true;
    setBusy(action);
    setError("");
    setNotice("");
    setConfirm(null);setDeleteConfirm(null);
    try {
      let message: string;
      if (action === "backup") {
        const path = await invoke<string>("backup_cache");
        message = "Копия создана и проверена: " + path;
      } else if (action === "restore") {
        if (!name) return;
        await invoke("storage_prepare_restore", { name });
        message = "Копия подготовлена. Полностью завершите Barabachka и запустите приложение снова.";
      } else if(action==="delete") {
        if(!name)return;
        const bytes=await invoke<number>("storage_delete_backup",{name});
        message="Копия удалена. Освобождено "+formatBytes(bytes);
      } else {
        await invoke("storage_cancel_restore");
        message = "Подготовленное восстановление отменено. Рабочая база и резервные копии сохранены.";
      }
      if (mounted.current) setNotice(message);
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      pendingAction.current = false;
      if (mounted.current) {
        setBusy(null);
        void refresh();onChanged?.();
      }
    }
  };

  const disabled = busy !== null || loading;
  return <section className="mb-3 rounded-[var(--radius-md)] border border-[var(--border)] p-4">
    <h4 className="mb-2 text-sm font-medium">Резервное копирование и восстановление</h4>
    <p className="text-xs text-[var(--muted)]">
      Копия содержит сохранённые письма, вложения, CRM, документы и настройки SQLite.
      Пароли и ключи из Keychain в неё не входят. Копии содержат конфиденциальную переписку;
      храните их на защищённом диске. Проверка большой базы может занять время и потребовать дополнительное место.
    </p>
    <div className="mt-3 flex flex-wrap gap-2">
      <button type="button" className={buttonClass} disabled={disabled} onClick={() => void perform("backup")}>
        {busy === "backup" ? "Создание и проверка…" : "Создать резервную копию"}
      </button>
      <button type="button" className={buttonClass} disabled={disabled} onClick={() => { setError(""); void refresh(); }}>
        {loading ? "Обновление…" : "Обновить список"}
      </button>
    </div>
    {status?.startup_error && <p role="alert" className="mt-3 break-words text-xs text-[var(--error)]">{status.startup_error}</p>}
    {status?.pending && <div className="mt-3 rounded-[var(--radius-sm)] border border-[var(--border)] p-3 text-xs">
      <p className="font-medium">Восстановление подготовлено или не завершено</p>
      <p className="mt-1 text-[var(--muted)]">
        {status.startup_error ? "Автоматический повтор заблокирован. Отмените попытку и выберите копию заново." : "Полностью закройте приложение и запустите его снова. До запуска рабочая база не заменяется."}
      </p>
      <button type="button" disabled={disabled} className={buttonClass + " mt-2"} onClick={() => void perform("cancel")}>Отменить восстановление</button>
    </div>}
    {status?.last_restore && <div className="mt-3 rounded-[var(--radius-sm)] border border-[var(--border)] p-3 text-xs">
      <p className="font-medium">Последнее восстановление: {dateLabel(status.last_restore.restored_at)}</p>
      {status.last_restore.rollback && <p className="mt-1 break-all">Копия предыдущей базы: {status.last_restore.rollback}</p>}
      <p className="mt-1 text-[var(--muted)]">SMTP требуют проверки: {status.last_restore.outgoing_held}; перемещения требуют проверки: {status.last_restore.moves_held}; отключено правил: {status.last_restore.rules_disabled}. Автоматическая синхронизация старых исходящих и платные AI/DaData-действия заблокированы; проверьте настройки перед возобновлением.</p>
    </div>}
    {status && <div className="mt-3">
      <p className="mb-1 text-xs text-[var(--muted)]">Копий: {status.backups.length} · {formatBytes(status.backups.reduce((sum,e)=>sum+e.bytes,0))}</p>
      {!status.backups.length && <p className="text-xs text-[var(--muted)]">Резервных копий пока нет.</p>}
      <div className="divide-y divide-[var(--border)]">
        {status.backups.map(entry => <div key={entry.name} className="flex flex-wrap items-center gap-2 py-2 text-xs">
          <div className="min-w-0 flex-1">
            <div className="break-all font-medium">{entry.name}</div>
            <div className="text-[var(--muted)]">{dateLabel(entry.modified_at)} · {formatBytes(entry.bytes)}</div>
            {!entry.restorable&&<div className="text-[var(--muted)]">Копия старой миграции</div>}
          </div>
          {entry.restorable&&<button type="button" disabled={disabled || status.pending} className={buttonClass} onClick={() => {setDeleteConfirm(null);setConfirm(entry);}}>Восстановить</button>}
          <button type="button" disabled={disabled||status.pending} className={buttonClass+" text-[var(--error)]"} onClick={()=>{setConfirm(null);setDeleteConfirm(entry);}}>Удалить</button>
        </div>)}
      </div>
    </div>}
    {deleteConfirm&&<div className="mt-3 rounded border border-[var(--border)] p-3 text-xs">
      <p>Удалить резервную копию от {dateLabel(deleteConfirm.modified_at)} ({formatBytes(deleteConfirm.bytes)})? Рабочие письма и вложения не удаляются. Восстановление из этой копии станет невозможно.</p>
      <div className="mt-2 flex gap-2"><button type="button" disabled={disabled||status?.pending} className={buttonClass+" text-[var(--error)]"} onClick={()=>void perform("delete",deleteConfirm.name)}>Удалить окончательно</button><button type="button" className={buttonClass} onClick={()=>setDeleteConfirm(null)}>Отмена</button></div>
    </div>}
    {confirm && <div className="mt-3 rounded-[var(--radius-sm)] border border-[var(--border)] p-3 text-xs">
      <p className="font-medium">Восстановить копию от {dateLabel(confirm.modified_at)}?</p>
      <p className="mt-2">После полного перезапуска рабочий профиль вернётся к состоянию этой копии. Более новые данные останутся в отдельной проверенной резервной копии прежней базы. Старые SMTP-операции не повторяются, перемещения переводятся на ручную проверку, правила и автоматическое обогащение отключаются.</p>
      <p className="mt-1 text-[var(--muted)]">Требуется место для подготовленной базы и копии текущего профиля. При ошибке проверки или нехватке места рабочая база не заменяется. Закройте все другие экземпляры приложения.</p>
      <div className="mt-3 flex flex-wrap gap-2">
        <button type="button" className={buttonClass} disabled={disabled} onClick={() => void perform("restore", confirm.name)}>Подготовить восстановление</button>
        <button type="button" className={buttonClass} onClick={() => setConfirm(null)}>Отмена</button>
      </div>
    </div>}
    {busy === "restore" && <p role="status" className="mt-2 text-xs text-[var(--muted)]">Проверяется и подготавливается отдельная копия базы…</p>}
    {notice && <p role="status" className="mt-3 break-words text-xs">{notice}</p>}
    {error && <p role="alert" className="mt-3 break-words text-xs text-[var(--error)]">{error}</p>}
  </section>;
}
