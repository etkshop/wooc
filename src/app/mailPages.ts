import { invoke } from "@tauri-apps/api/core";

export type MailAccount = { host: string; port: number; login: string };
export type FolderCursor = { date_utc:number;local_id:number };
export type InboxCursor = { validity:number;starred:number;date_utc:number;uid:number;account_key:string;folder:string };
export type FolderCount = { folder: string; total: number; unread: number };
export type Page<T, C> = { items: T[]; next_cursor: C | null };
export type InboxItem<T> = { account_key: string; login: string; header: T };

const PAGE_SIZE = 100;
function accountArgs({ host, port, login }: MailAccount): MailAccount {
  return { host, port, login };
}

export function fetchFolderPage<T>(account: MailAccount, folder: string, cursor: FolderCursor | null = null) {
  return invoke<Page<T, FolderCursor>>("cached_mail_page", {
    ...accountArgs(account), folder, cursor, limit: PAGE_SIZE,
  });
}

export function fetchInboxPage<T>(accounts: MailAccount[], cursor: InboxCursor | null = null) {
  return invoke<Page<InboxItem<T>, InboxCursor>>("cached_inbox_page", {
    accounts: accounts.map(accountArgs), cursor, limit: PAGE_SIZE,
  });
}

export async function fetchFolderCounts(accounts: MailAccount[]) {
  return Promise.all(accounts.map(async account => ({
    accountKey: JSON.stringify([account.host, account.port, account.login]),
    login: account.login,
    folders: await invoke<FolderCount[]>("cached_mail_counts", accountArgs(account)),
  })));
}
