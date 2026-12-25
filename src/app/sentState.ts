type AttachmentShape = { section?: string | null; size: number };
type SentCopyShape = {
  id: number;
  folder?: string;
  outgoingId?: string;
  remote?: unknown;
  body: string;
  html?: string | null;
  preview: string;
  bodyPending?: boolean;
  attachment?: boolean;
  attachments?: AttachmentShape[];
};

export function beginSentRefresh(latest: Map<string, number>, operationId: string | undefined, request: number) {
  latest.set(operationId ?? "*", request);
}

/** Reject and supersede stale full/targeted local-sent responses. */
export function canApplySentResponse(latest: ReadonlyMap<string, number>, operationId: string | undefined, request: number): boolean {
  if (latest.get(operationId ?? "*") !== request) return false;
  // A newer full refresh supersedes earlier per-operation responses too.
  return !(operationId && (latest.get("*") ?? 0) > request);
}

/** Rows a response may replace: one operation for targeted, or everything not newer than a full response. */
export function sentCopyReplacePredicate(latest: ReadonlyMap<string, number>, operationId: string | undefined, request: number) {
  return operationId
    ? (id: string) => id === operationId
    : (id: string) => (latest.get(id) ?? 0) <= request;
}

/** Bulk responses intentionally omit sizes; keep a measured size for the same immutable MIME part. */
export function preserveSentAttachmentSizes<E extends { attachments?: AttachmentShape[] }>(
  previous: E | undefined,
  candidate: E,
): E {
  if (!previous?.attachments || !candidate.attachments) return candidate;
  return {
    ...candidate,
    attachments: candidate.attachments.map(file => {
      const saved = previous.attachments?.find(item => item.section === file.section);
      return file.size < 0 && saved && saved.size >= 0 ? { ...file, size: saved.size } : file;
    }),
  };
}

/** Merges refreshed local copies without duplicating already linked server messages. */
export function mergeSentCopies<E extends SentCopyShape>(
  old: E[],
  copies: E[],
  replace: (operationId: string) => boolean,
): E[] {
  const removed = old.filter(item => item.folder !== "local-sent" || !replace(item.outgoingId ?? ""));
  const added: E[] = [];
  for (const copy of copies) {
    const id = copy.outgoingId ?? "";
    if (!replace(id) || old.some(item => Boolean(item.remote) && item.outgoingId === copy.outgoingId)) continue;
    const previous = old.find(item => item.folder === "local-sent" && item.outgoingId === copy.outgoingId);
    added.push(preserveSentAttachmentSizes(previous, copy));
  }
  return [...removed, ...added];
}

/** Replaces the local SMTP copy with its verified server header/body, preserving offline body and attachments. */
export function handoffLocalSentCopy<E extends SentCopyShape>(linked: E, copy: E | undefined): E {
  if (!copy) return linked;
  const attachments = copy.attachments?.map(file => ({
    ...file,
    section: file.section ? `local-sent:${file.section}` : null,
  }));
  return {
    ...linked,
    body: copy.body,
    html: copy.html,
    preview: copy.preview,
    bodyPending: false,
    attachment: copy.attachment ?? linked.attachment,
    attachments: attachments as E["attachments"],
  };
}

export function handoffSelectedId(selectedId: number | null, previousLocalId: number, linkedId: number): number | null {
  return selectedId === previousLocalId ? linkedId : selectedId;
}
