export type SearchDocumentSource = {
  accountKey: string;
  folder: string;
  validity: number;
  uid: number;
  messageId: string;
  attachmentId: number;
  filename: string;
  documentId: number;
  extractionId: number | null;
  extractor: string;
  kind: string;
  locator: Record<string, unknown>;
  excerpt: string;
};

type SourceEmailShape = { account?: string; remote?: { folder: string; validity: number; uid: number } };
type AccountShape = { login: string; key: string };

export function searchSourceLabel(source: SearchDocumentSource): string {
  const loc = source.locator ?? {};
  const page = typeof loc.page === "number" ? loc.page : null;
  if (source.kind === "ocr") {
    const rotation = typeof loc.rotation === "number" && loc.rotation ? ` · поворот ${loc.rotation}°` : "";
    const confidence = typeof loc.confidence === "number" ? ` · ${Math.round(loc.confidence)}%` : "";
    return `OCR${page ? ` · стр. ${page}` : ""}${rotation}${confidence}`;
  }
  if (source.kind === "invoice") {
    const number = typeof loc.invoice_number === "string" && loc.invoice_number ? ` №${loc.invoice_number}` : "";
    const date = typeof loc.invoice_date === "string" && loc.invoice_date ? ` от ${loc.invoice_date}` : "";
    const inn = typeof loc.buyer_inn === "string" && loc.buyer_inn ? ` · ИНН ${loc.buyer_inn}` : "";
    return `Счёт${number}${date}${inn}`;
  }
  if (source.kind === "cell") {
    const table = loc.table && typeof loc.table === "object" ? loc.table as Record<string, unknown> : {};
    const sheet = typeof table.sheet === "string" ? table.sheet : typeof table.table === "number" ? `таблица ${table.table}` : "";
    const row = typeof loc.row === "number" ? `R${loc.row}` : "";
    const column = typeof loc.column === "number" ? `C${loc.column}` : "";
    return ["Ячейка", sheet, [row, column].filter(Boolean).join(":")].filter(Boolean).join(" · ");
  }
  const extractor = source.extractor ? source.extractor.toUpperCase() : "Документ";
  return `${extractor}${page ? ` · стр. ${page}` : ""}`;
}

export function searchSourceEmail<T extends SourceEmailShape>(source: SearchDocumentSource, emails: T[], accounts?: AccountShape[]): T | undefined {
  const login = accounts?.find(account => account.key === source.accountKey)?.login;
  if (!login) return undefined;
  return emails.find(email => {
    if (email.account !== login) return false;
    const remote = email.remote;
    return Boolean(remote && remote.folder === source.folder && remote.validity === source.validity && remote.uid === source.uid);
  });
}
