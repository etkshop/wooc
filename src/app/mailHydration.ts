import type { Email, AttachmentInfo } from "./components/EmailList";

export type MailSegment = { kind: "body" | "quote" | "signature"; text: string };

export type HydratedMail = {
  text: string;
  html: string | null;
  segments: MailSegment[];
  attachments: AttachmentInfo[];
  body_cached: boolean;
  attachment_error?: boolean;
};

export type HydrationLoadResult = {
  data: HydratedMail;
  stale: boolean;
  key: string;
};

/** IMAP content is immutable for a UID within UIDVALIDITY. Flag/header revisions do not change it. */
export function mailCacheKey(email: Pick<Email, "id" | "revision" | "account" | "remote">): string {
  const remote = email.remote;
  return [
    email.id,
    email.account ?? "",
    remote?.folder ?? "",
    remote?.validity ?? 0,
    remote?.uid ?? 0,
  ].join("|");
}

function emptyHydration(): HydratedMail {
  return {
    text: "",
    html: null,
    segments: [],
    attachments: [],
    body_cached: false,
    attachment_error: false,
  };
}

function previewFromHydration(data: HydratedMail): string | undefined {
  if (!data.body_cached) return undefined;
  const body = data.segments
    .filter(segment => segment.kind === "body")
    .map(segment => segment.text)
    .join(" ")
    .replace(/\s+/g, " ")
    .trim();
  return (body || data.text.replace(/\s+/g, " ").trim()).slice(0, 160);
}

/** Applies a hydration result to one message without touching unrelated fields. */
export function applyMailHydration(email: Email, data: HydratedMail): Email {
  if (data.body_cached) {
    const preview = previewFromHydration(data) || email.preview;
    // An incomplete hydration must not erase a positive server MIME indicator.
    const attachment = data.attachments.length > 0 || email.attachment === true;
    const attachmentError = Boolean(data.attachment_error);
    if (
      email.body === data.text &&
      email.html === data.html &&
      email.segments === data.segments &&
      email.preview === preview &&
      email.attachments === data.attachments &&
      email.attachment === attachment &&
      email.attachmentError === attachmentError &&
      email.bodyPending === false
    ) {
      return email;
    }
    return {
      ...email,
      body: data.text,
      html: data.html,
      segments: data.segments,
      preview,
      attachments: data.attachments,
      attachment,
      attachmentError,
      bodyPending: false,
    };
  }
  // A partial metadata response must never hide an already loaded message.
  // An incomplete hydration must not erase a positive server MIME indicator.
    const attachment = data.attachments.length > 0 || email.attachment === true;
  const attachmentError = Boolean(data.attachment_error);
  const pending = email.bodyPending !== false;
  if (
    email.attachments === data.attachments &&
    email.attachment === attachment &&
    email.attachmentError === attachmentError &&
    email.bodyPending === pending
  ) {
    return email;
  }
  return {
    ...email,
    attachments: data.attachments,
    attachment,
    attachmentError,
    bodyPending: pending,
  };
}

export function estimateHydrationChars(data: HydratedMail): number {
  let size = data.text.length + (data.html?.length ?? 0);
  for (const segment of data.segments) size += segment.text.length + segment.kind.length;
  for (const item of data.attachments) size += item.filename.length + item.mime_type.length + 64;
  return size;
}

type CacheEntry = { id: number; key: string; data: HydratedMail; chars: number };
type InflightEntry = { id: number; key: string; promise: Promise<HydrationLoadResult> };
type QueuedTask = () => void;

/**
 * Bounded LRU cache with in-flight deduplication, concurrency limiting,
 * stale-response rejection and protected visible messages. A changed
 * location gets a new key; old entries for the same id are dropped.
 */
export class MailHydrationCache {
  readonly maxEntries: number;
  readonly maxChars: number;
  readonly maxConcurrent: number;
  private entries = new Map<string, CacheEntry>();
  private inflight = new Map<string, InflightEntry>();
  private generations = new Map<number, number>();
  private queue: QueuedTask[] = [];
  private active = 0;
  private totalChars = 0;

  constructor(maxEntries = 100, maxChars = 8_000_000, maxConcurrent = 2) {
    this.maxEntries = Math.max(1, maxEntries);
    this.maxChars = Math.max(1, maxChars);
    this.maxConcurrent = Math.max(1, maxConcurrent);
  }

  private generation(id: number): number {
    return this.generations.get(id) ?? 0;
  }

  generationOf(id: number): number {
    return this.generation(id);
  }

  isCurrentGeneration(id: number, generation: number): boolean {
    return this.generation(id) === generation;
  }

  get(email: Email): HydratedMail | undefined {
    const key = mailCacheKey(email);
    const entry = this.entries.get(key);
    if (!entry || entry.id !== email.id) {
      this.dropOtherEntriesForMail(email.id, key);
      return undefined;
    }
    // Refresh LRU position.
    this.entries.delete(key);
    this.entries.set(key, entry);
    return entry.data;
  }

  has(email: Email): boolean {
    const key = mailCacheKey(email);
    const entry = this.entries.get(key);
    return Boolean(entry && entry.id === email.id);
  }

  private dropOtherEntriesForMail(id: number, keepKey: string) {
    for (const [key, entry] of this.entries) {
      if (entry.id === id && key !== keepKey) {
        if (!this.dropEntry(key, entry)) break;
      }
    }
  }

  private dropEntry(key: string, entry: CacheEntry): boolean {
    if (!this.entries.delete(key)) return false;
    this.totalChars -= entry.chars;
    return true;
  }

  private store(
    email: Email,
    key: string,
    data: HydratedMail,
    protectedIds?: ReadonlySet<number>,
  ) {
    for (const [existingKey, entry] of this.entries) {
      if (entry.id === email.id && existingKey !== key) this.dropEntry(existingKey, entry);
    }
    const existing = this.entries.get(key);
    if (existing) this.dropEntry(key, existing);
    const chars = estimateHydrationChars(data);
    this.entries.set(key, { id: email.id, key, data, chars });
    this.totalChars += chars;
    this.evict(protectedIds);
  }

  private evict(protectedIds?: ReadonlySet<number>) {
    const over = () =>
      this.entries.size > this.maxEntries ||
      (this.totalChars > this.maxChars && this.entries.size > 1);
    if (!over()) return;
    for (const [key, entry] of this.entries) {
      if (!over()) break;
      if (protectedIds?.has(entry.id)) continue;
      this.dropEntry(key, entry);
    }
  }

  set(email: Email, data: HydratedMail, protectedIds?: ReadonlySet<number>) {
    this.store(email, mailCacheKey(email), data, protectedIds);
  }

  /** Updates an already cached entry after a background body download. */
  updateIfCached(email: Email, data: HydratedMail, protectedIds?: ReadonlySet<number>) {
    const key = mailCacheKey(email);
    if (!this.entries.has(key)) return false;
    this.store(email, key, data, protectedIds);
    return true;
  }

  /** Drops cached data and marks in-flight responses for this id as stale. */
  invalidate(id: number) {
    this.generations.set(id, this.generation(id) + 1);
    for (const [key, entry] of this.entries) {
      if (entry.id === id) this.dropEntry(key, entry);
    }
    for (const [key, entry] of this.inflight) {
      if (entry.id === id) this.inflight.delete(key);
    }
  }

  invalidateAll() {
    const ids = new Set<number>([
      ...[...this.entries.values()].map(entry => entry.id),
      ...[...this.inflight.values()].map(entry => entry.id),
    ]);
    for (const id of ids) this.generations.set(id, this.generation(id) + 1);
    this.entries.clear();
    this.inflight.clear();
    this.totalChars = 0;
  }

  private pump() {
    while (this.active < this.maxConcurrent && this.queue.length > 0) {
      const task = this.queue.shift()!;
      this.active += 1;
      task();
    }
  }

  private schedule(task: () => Promise<void>, priority = false) {
    const run = () => {
      void task().finally(() => {
        this.active -= 1;
        this.pump();
      });
    };
    if (priority) this.queue.unshift(run);
    else this.queue.push(run);
    this.pump();
  }

  get size() {
    return this.entries.size;
  }

  get inflightCount() {
    return this.inflight.size;
  }

  get queuedCount() {
    return this.queue.length;
  }

  get chars() {
    return this.totalChars;
  }

  load(
    email: Email,
    loader: () => Promise<HydratedMail>,
    protectedIds?: ReadonlySet<number>,
    priority = false,
  ): Promise<HydrationLoadResult> {
    const key = mailCacheKey(email);
    const cached = this.get(email);
    if (cached) return Promise.resolve({ data: cached, stale: false, key });
    const current = this.inflight.get(key);
    const generation = this.generation(email.id);
    if (current && current.id === email.id && current.key === key) return current.promise;
    let start!: () => void;
    const started = new Promise<void>(resolve => {
      start = resolve;
    });
    let promise!: Promise<HydrationLoadResult>;
    promise = started
      .then(async (): Promise<HydrationLoadResult> => {
        if (this.generation(email.id) !== generation) {
          if (this.inflight.get(key)?.promise === promise) this.inflight.delete(key);
          return {
            data: emptyHydration(),
            stale: true,
            key,
          };
        }
        const data = await loader();
        const stale = this.generation(email.id) !== generation;
        if (!stale) this.store(email, key, data, protectedIds);
        if (this.inflight.get(key)?.promise === promise) this.inflight.delete(key);
        return { data, stale, key };
      })
      .catch(error => {
        if (this.inflight.get(key)?.promise === promise) this.inflight.delete(key);
        throw error;
      });
    this.inflight.set(key, { id: email.id, key, promise });
    this.schedule(async () => {
      start();
      try {
        await promise;
      } catch {
        // The caller observes the rejection through the returned promise.
      }
    }, priority);
    return promise;
  }
}

/** Coalesces bursts of backend events into one refresh; local actions can flush immediately. */
export function createRefreshScheduler(
  refresh: () => void,
  delayMs = 120,
  timers: {
    set: (callback: () => void, delay: number) => unknown;
    clear: (handle: unknown) => void;
  } = {
    set: (callback, delay) => globalThis.setTimeout(callback, delay),
    clear: handle => globalThis.clearTimeout(handle as ReturnType<typeof setTimeout>),
  },
) {
  let timer: unknown;
  let dirty = false;
  const run = () => {
    timer = undefined;
    dirty = false;
    refresh();
  };
  return {
    schedule() {
      dirty = true;
      if (timer !== undefined) return;
      timer = timers.set(run, delayMs);
    },
    flush() {
      if (timer !== undefined) {
        timers.clear(timer);
        timer = undefined;
      }
      if (dirty) run();
    },
    cancel() {
      if (timer !== undefined) timers.clear(timer);
      timer = undefined;
      dirty = false;
    },
    get pending() {
      return dirty || timer !== undefined;
    },
  };
}
