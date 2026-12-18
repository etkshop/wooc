export function folderName(raw: string): string {
  return raw.replace(/&([A-Za-z0-9+,]*)-/g, (original, encoded: string) => {
    if (!encoded) return "&";
    try {
      const base = encoded.replace(/,/g, "/");
      const bytes = atob(base.padEnd(Math.ceil(base.length / 4) * 4, "="));
      if (bytes.length % 2) return original;
      let result = "";
      for (let i = 0; i < bytes.length; i += 2)
        result += String.fromCharCode(bytes.charCodeAt(i) * 256 + bytes.charCodeAt(i + 1));
      return result;
    } catch { return original; }
  });
}

const SYSTEM_ATTRIBUTE_LABELS: Record<string, string> = {
  inbox: "Входящие",
  sent: "Отправленные",
  drafts: "Черновики",
  trash: "Удалённые",
  junk: "Спам",
  archive: "Архив",
  all: "Все письма",
  flagged: "Помеченные",
  important: "Важные",
};

const SYSTEM_NAME_LABELS: Record<string, string> = {
  inbox: "Входящие",
  sent: "Отправленные",
  "sent items": "Отправленные",
  "sent messages": "Отправленные",
  отправленные: "Отправленные",
  drafts: "Черновики",
  draft: "Черновики",
  черновики: "Черновики",
  trash: "Удалённые",
  deleted: "Удалённые",
  "deleted items": "Удалённые",
  "deleted messages": "Удалённые",
  корзина: "Удалённые",
  удаленные: "Удалённые",
  "удалённые": "Удалённые",
  junk: "Спам",
  spam: "Спам",
  спам: "Спам",
  archive: "Архив",
  archives: "Архив",
  архив: "Архив",
  "all mail": "Все письма",
  "вся почта": "Все письма",
  flagged: "Помеченные",
  important: "Важные",
  важные: "Важные",
};

/** Display-only localization of standard IMAP folders. Never used as a real mailbox name. */
export function folderDisplayName(raw: string, attributes: string[] = [], delimiter: string | null = null): string {
  const decoded = folderName(raw);
  const leaf = delimiter ? decoded.split(delimiter).at(-1) || decoded : decoded;
  if (leaf.trim().toUpperCase() === "INBOX") return "Входящие";
  for (const attribute of attributes) {
    const key = attribute.trim().replace(/^\\+/, "").toLowerCase();
    if (SYSTEM_ATTRIBUTE_LABELS[key]) return SYSTEM_ATTRIBUTE_LABELS[key];
  }
  return SYSTEM_NAME_LABELS[leaf.trim().toLowerCase()] ?? leaf;
}
