import type { MailStatus, MailStatusState } from "./components/Sidebar";

export type SyncProgressEntry = {
  account: string;
  folder: string;
  total?: number;
  completed?: number;
  status: "ready" | "syncing" | "error";
};

export type OutboxEntry = { status: string; error?: string | null; warning_dismissed?: boolean };

export function isSentCopyPending(o: OutboxEntry): boolean {
  return o.status === "accepted" || o.status === "append_pending";
}

export function requiresOutgoingAttention(o: OutboxEntry): boolean {
  return o.status !== "synced" && !(isSentCopyPending(o) && o.warning_dismissed);
}
export type MoveJobEntry = { phase: string };

export type MailStatusInput = {
  savedAccounts: { login: string }[];
  activeLogins: string[];
  syncProgress: SyncProgressEntry[];
  remoteFolders: { account?: string; name: string; attributes: string[] }[];
  outbox: OutboxEntry[];
  moveJobs: MoveJobEntry[];
  inlinePending: number;
  online: boolean;
};

function status(state: MailStatusState, label: string, detail?: string): MailStatus {
  return { state, label, detail };
}

/**
 * Derives an honest global mail status from all available local signals.
 * A single `ready` folder is never treated as global synchronization.
 */
export function computeMailStatus(input: MailStatusInput): MailStatus {
  const { savedAccounts, syncProgress, remoteFolders, outbox, moveJobs } = input;
  if (!savedAccounts.length) {
    return status("unknown", "Аккаунты не настроены", "Добавьте почтовый аккаунт в настройках.");
  }

  const syncErrors = syncProgress.filter(p => p.status === "error");
  const failedOutbox = outbox.filter(o => !isSentCopyPending(o) && o.status !== "synced" && o.status !== "uncertain" && (o.status === "failed" || !!o.error));
  const uncertainOutbox = outbox.filter(o => o.status === "uncertain");
  const copyWarnings = outbox.filter(o => isSentCopyPending(o) && requiresOutgoingAttention(o) && !!o.error);
  const pendingCopies = outbox.filter(o => isSentCopyPending(o) && requiresOutgoingAttention(o));
  const dismissedCopies = outbox.filter(o => isSentCopyPending(o) && o.warning_dismissed).length;
  const reviewMoves = moveJobs.filter(j => j.phase === "review");
  if (syncErrors.length || failedOutbox.length || uncertainOutbox.length || reviewMoves.length || copyWarnings.length) {
    const parts: string[] = [];
    if (syncErrors.length) {
      parts.push(`Ошибки синхронизации: ${syncErrors.map(p => `${p.account} / ${p.folder}`).join("; ")}.`);
    }
    if (failedOutbox.length) parts.push(`Ошибки отправки: ${failedOutbox.length}. Откройте журнал отправки.`);
    if (copyWarnings.length) parts.push(`Серверные копии не подтверждены: ${copyWarnings.length}. Откройте журнал отправки.`);
    if (uncertainOutbox.length) parts.push("Есть неподтверждённые исходящие операции. Откройте журнал отправки.");
    if (reviewMoves.length) parts.push(`Перемещения требуют проверки: ${reviewMoves.length}.`);
    return status("attention", "Требуется внимание", parts.join(" "));
  }

  const sending = input.inlinePending > 0 || outbox.some(o => o.status === "queued" || o.status === "sending");
  if (sending) {
    return status("sending", "Отправка…", "Письма в очереди отправки. Повторная отправка не требуется.");
  }

  const activeMoves = moveJobs.filter(j => ["queued", "dispatch", "verify"].includes(j.phase));
  const syncing = syncProgress.filter(p => p.status === "syncing");
  if (syncing.length || activeMoves.length || pendingCopies.length) {
    const detail = [
      syncing.length ? `Получение писем с сервера: ${syncing.length} папк(и).` : "",
      activeMoves.length ? `Перемещения в обработке: ${activeMoves.length}.` : "",
      pendingCopies.length ? `Проверка серверных копий: ${pendingCopies.length}.` : "",
    ].filter(Boolean).join(" ");
    return status("syncing", syncing.length || pendingCopies.length ? "Синхронизация…" : "Перемещение…", detail);
  }

  if (!input.online) {
    return status("local", "Нет сети", "Показаны локальные данные. Синхронизация возобновится после подключения.");
  }

  const active = new Set(input.activeLogins);
  const connectedAccounts = savedAccounts.filter(a => active.has(a.login));
  if (connectedAccounts.length === 0) {
    return status("local", "Локальный режим", "Аккаунты сохранены, но активное подключение не установлено.");
  }
  if (connectedAccounts.length < savedAccounts.length) {
    return status(
      "unknown",
      "Нет полных данных",
      `Подключено аккаунтов: ${connectedAccounts.length} из ${savedAccounts.length}. Состояние синхронизации не подтверждено для всех аккаунтов.`,
    );
  }

  let total = 0;
  let ready = 0;
  const incompleteAccounts: string[] = [];
  for (const account of savedAccounts) {
    const folders = remoteFolders.filter(f => f.account === account.login);
    if (folders.length === 0) {
      incompleteAccounts.push(account.login);
      continue;
    }
    const names = new Set([
      "INBOX",
      ...folders
        .filter(f => !f.attributes.some(a => /noselect/i.test(a)))
        .map(f => f.name),
    ]);
    for (const name of names) {
      total++;
      const progress = syncProgress.find(p => p.account === account.login && p.folder === name);
      if (progress?.status === "ready") ready++;
    }
  }

  if (incompleteAccounts.length || total === 0) {
    return status(
      "unknown",
      "Нет полных данных",
      "Список папок или состояние синхронизации доступны не для всех аккаунтов. Ложный успех не показывается.",
    );
  }
  if (ready === total) {
    return status("synced", "Синхронизировано", "Все папки всех подключённых аккаунтов сообщили о завершении синхронизации." + (dismissedCopies ? ` Закрытые предупреждения о серверных копиях: ${dismissedCopies}. История доступна в журнале.` : ""));
  }
  return status(
    "unknown",
    "Нет полных данных",
    `Синхронизировано папок: ${ready} из ${total}. Остальные ещё не сообщали о завершении.`,
  );
}
