export interface Label {
  id: number;
  name: string;
  color: string;
}

export const URGENT_LABEL_NAME = "Срочно";
export const URGENT_LABEL_COLOR = "#dc2626";
export const LABEL_PALETTE = [
  "#dc2626",
  "#ea580c",
  "#d97706",
  "#16a34a",
  "#0d9488",
  "#2563eb",
  "#5271ff",
  "#7c3aed",
  "#c026d3",
  "#64748b",
] as const;

export function isUrgentLabelName(name: string): boolean {
  return name.trim().toLowerCase() === URGENT_LABEL_NAME.toLowerCase();
}

export function isUrgentLabel(label: Pick<Label, "name">): boolean {
  return isUrgentLabelName(label.name);
}

export interface MailTemplate {
  id: string;
  name: string;
  subject: string;
  bodyText: string;
  bodyHtml: string;
  category: string;
  favorite: boolean;
}

export interface Signature {
  id: string;
  account: string;
  name: string;
  bodyHtml: string;
  bodyText: string;
  isDefaultNew: boolean;
  isDefaultReply: boolean;
  isDefaultForward: boolean;
}

export interface RuleCondition {
  field: string;
  operator: string;
  value: string;
}

export interface RuleAction {
  type: string;
  value: string;
}

export interface MailRule {
  id?: number;
  name: string;
  enabled: boolean;
  priority: number;
  stop: boolean;
  matchMode: "all" | "any";
  conditions: RuleCondition[];
  actions: RuleAction[];
}

export interface SearchFilters {
  query?: string;
  subject?: string;
  sender?: string;
  recipient?: string;
  body?: string;
  attachmentName?: string;
  attachmentType?: string;
  hasAttachment?: boolean | null;
  dateFrom?: number | null;
  dateTo?: number | null;
  account?: string | null;
  folder?: string;
  labels?: number[];
  unread?: boolean | null;
  starred?: boolean | null;
}

export const EMPTY_SEARCH_FILTERS: SearchFilters = {
  query: "",
  subject: "",
  sender: "",
  recipient: "",
  body: "",
  attachmentName: "",
  attachmentType: "",
  hasAttachment: null,
  dateFrom: null,
  dateTo: null,
  account: null,
  folder: "",
  labels: [],
  unread: null,
  starred: null,
};

export function activeFilterCount(f: SearchFilters): number {
  let n = 0;
  if (f.query?.trim()) n++;
  if (f.subject?.trim()) n++;
  if (f.sender?.trim()) n++;
  if (f.recipient?.trim()) n++;
  if (f.body?.trim()) n++;
  if (f.attachmentName?.trim()) n++;
  if (f.attachmentType?.trim()) n++;
  if (f.hasAttachment !== null && f.hasAttachment !== undefined) n++;
  if (f.dateFrom) n++;
  if (f.dateTo) n++;
  if (f.account) n++;
  if (f.folder?.trim()) n++;
  if (f.labels?.length) n++;
  if (f.unread !== null && f.unread !== undefined) n++;
  if (f.starred !== null && f.starred !== undefined) n++;
  return n;
}

export function searchFiltersActive(f: SearchFilters, text: string): boolean {
  return !!text.trim() || activeFilterCount(f) > 0;
}
