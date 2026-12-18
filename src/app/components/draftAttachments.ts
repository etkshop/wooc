export const MAX_DRAFT_ATTACHMENT_BYTES = 16 * 1024 * 1024;
export const DRAFT_ATTACHMENT_LIMIT_MESSAGE = "Общий размер вложений не должен превышать 16 МБ.";

export interface DraftAttachment {
  name: string;
  mime: string;
  bytes: number[];
}

export function draftAttachmentsSize(attachments: DraftAttachment[] = []): number {
  return attachments.reduce((total, file) => total + file.bytes.length, 0);
}

export function canAddDraftAttachments(existing: DraftAttachment[] = [], files: { size: number }[]): boolean {
  const added = files.reduce((total, file) => total + file.size, 0);
  return added + draftAttachmentsSize(existing) <= MAX_DRAFT_ATTACHMENT_BYTES;
}

export async function addDraftAttachments(
  existing: DraftAttachment[] = [],
  files: FileList | File[],
): Promise<{ attachments: DraftAttachment[]; error?: string }> {
  const selected = Array.from(files);
  if (!selected.length) return { attachments: existing };
  if (!canAddDraftAttachments(existing, selected)) {
    return { attachments: existing, error: DRAFT_ATTACHMENT_LIMIT_MESSAGE };
  }
  const added = await Promise.all(
    selected.map(async (file) => ({
      name: file.name,
      mime: file.type || "application/octet-stream",
      bytes: Array.from(new Uint8Array(await file.arrayBuffer())),
    })),
  );
  if (draftAttachmentsSize([...existing, ...added]) > MAX_DRAFT_ATTACHMENT_BYTES) {
    return { attachments: existing, error: DRAFT_ATTACHMENT_LIMIT_MESSAGE };
  }
  return { attachments: [...existing, ...added] };
}
