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

/** Only the currently open reader keeps full remote content in React.
 * SQLite and the bounded hydration cache still own the original data.
 * Local drafts and outgoing-operation copies must never be dehydrated here. */
export function releaseInactiveMailBody(email:Email,protectedIds:ReadonlySet<number>):Email {
  if(!email.remote||email.localDraft||email.outgoingId||protectedIds.has(email.id))return email;
  if(!email.body&&!email.html&&!email.segments?.length&&email.bodyPending!==false)return email;
  return {...email,body:"",html:null,segments:undefined,bodyPending:true};
}
export function releaseInactiveMailBodies(emails:Email[],protectedIds:ReadonlySet<number>):Email[]{
  let changed=false;
  const next=emails.map(email=>{
    const released=releaseInactiveMailBody(email,protectedIds);
    if(released!==email)changed=true;
    return released;
  });
  return changed?next:emails;
}

export function estimateHydrationChars(data: HydratedMail): number {
  let size = data.text.length + (data.html?.length ?? 0);
  for (const segment of data.segments) size += segment.text.length + segment.kind.length;
  for (const item of data.attachments) size += item.filename.length + item.mime_type.length + 64;
  return size;
}

type CacheEntry = { id: number; key: string; data: HydratedMail; chars: number };
type InflightEntry = { id: number; key: string; promise: Promise<HydrationLoadResult>; priority: "foreground" | "background"; started: boolean };
type LoadPriority = "foreground" | "background";
type QueueEntry = {
  id: number;
  key: string;
  generation: number;
  priority: LoadPriority;
  loader: () => Promise<HydratedMail>;
  protectedIds?: ReadonlySet<number>;
  started: boolean;
  settled: boolean;
  resolve: (result: HydrationLoadResult) => void;
  reject: (error: unknown) => void;
  promise: Promise<HydrationLoadResult>;
};

/**
 * Bounded LRU cache with in-flight deduplication, concurrency limiting,
 * stale-response rejection and protected visible messages. A changed
 * location gets a new key; old entries for the same id are dropped.
 *
 * Foreground requests (the open message / expanded thread) overtake queued
 * background hydrations and promote an already queued request instead of
 * duplicating it. Queued background requests are bounded; stale queued tasks
 * are cancelled immediately on invalidation. A fairness burst guarantees that
 * continuous foreground load cannot starve background work.
 */
export class MailHydrationCache {
  readonly maxEntries: number;
  readonly maxChars: number;
  readonly maxConcurrent: number;
  readonly maxBackgroundQueued: number;
  readonly maxForegroundBurst: number;
  private entries = new Map<string, CacheEntry>();
  private inflight = new Map<string, InflightEntry>();
  private generations = new Map<number, number>();
  private foregroundQueue: QueueEntry[] = [];
  private backgroundQueue: QueueEntry[] = [];
  private active = 0;
  private activeBackground = 0;
  private foregroundBurst = 0;
  private droppedBackground = 0;
  private totalChars = 0;

  constructor(
    maxEntries = 100,
    maxChars = 8_000_000,
    maxConcurrent = 2,
    maxBackgroundQueued = 64,
    maxForegroundBurst = 4,
  ) {
    this.maxEntries = Math.max(1, maxEntries);
    this.maxChars = Math.max(1, maxChars);
    this.maxConcurrent = Math.max(1, maxConcurrent);
    this.maxBackgroundQueued = Math.max(1, maxBackgroundQueued);
    this.maxForegroundBurst = Math.max(1, maxForegroundBurst);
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

  private inQueue(entry: QueueEntry) {
    return this.foregroundQueue.includes(entry) || this.backgroundQueue.includes(entry);
  }

  private cancelQueued(entry: QueueEntry) {
    if (entry.started || entry.settled) return;
    const foreground = this.foregroundQueue.indexOf(entry);
    if (foreground >= 0) this.foregroundQueue.splice(foreground, 1);
    const background = this.backgroundQueue.indexOf(entry);
    if (background >= 0) this.backgroundQueue.splice(background, 1);
    this.settleStale(entry);
  }

  private settleStale(entry: QueueEntry) {
    if (entry.settled) return;
    entry.settled = true;
    if (this.inflight.get(entry.key)?.promise === entry.promise) {
      this.inflight.delete(entry.key);
    }
    entry.resolve({ data: emptyHydration(), stale: true, key: entry.key });
  }

  private cancelQueuedForId(id: number, keepKey?: string) {
    for (const entry of [...this.foregroundQueue, ...this.backgroundQueue]) {
      if (entry.id !== id) continue;
      if (keepKey !== undefined && entry.key === keepKey) continue;
      this.cancelQueued(entry);
    }
  }

  /** Drop queued reader requests after leaving their selection; active reads
   * may finish and populate the bounded cache. Background work is untouched. */
  cancelInactiveReaderLoads(protectedIds:ReadonlySet<number>){
    for(const entry of [...this.foregroundQueue]){
      if(!protectedIds.has(entry.id))this.cancelQueued(entry);
    }
  }

  /** Drops cached data and marks in-flight responses for this id as stale. */
  invalidate(id: number) {
    this.generations.set(id, this.generation(id) + 1);
    this.cancelQueuedForId(id);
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
      ...[...this.foregroundQueue, ...this.backgroundQueue].map(entry => entry.id),
    ]);
    for (const id of ids) this.generations.set(id, this.generation(id) + 1);
    for (const entry of [...this.foregroundQueue, ...this.backgroundQueue]) {
      this.cancelQueued(entry);
    }
    this.foregroundQueue = [];
    this.backgroundQueue = [];
    this.entries.clear();
    this.inflight.clear();
    this.totalChars = 0;
    this.foregroundBurst = 0;
  }

  private pump() {
    while (this.active < this.maxConcurrent) {
      const foreground = this.foregroundQueue[0];
      const background = this.backgroundQueue[0];
      if (!foreground && !background) break;
      let entry: QueueEntry;
      const fairTurn =
        Boolean(foreground && background) &&
        this.foregroundBurst >= this.maxForegroundBurst;
      if (foreground && !fairTurn) {
        entry = this.foregroundQueue.shift()!;
        this.foregroundBurst = background ? this.foregroundBurst + 1 : 0;
      } else {
        entry = this.backgroundQueue.shift()!;
        this.foregroundBurst = 0;
      }
      this.startEntry(entry);
    }
  }

  private startEntry(entry: QueueEntry) {
    entry.started = true;
    const inflight = this.inflight.get(entry.key);
    if (inflight?.promise === entry.promise) inflight.started = true;
    this.active += 1;
    if (entry.priority === "background") this.activeBackground += 1;
    void this.runEntry(entry).finally(() => {
      this.active -= 1;
      if (entry.priority === "background") this.activeBackground -= 1;
      this.pump();
    });
  }

  private async runEntry(entry: QueueEntry) {
    try {
      if (this.generation(entry.id) !== entry.generation) {
        this.settleStale(entry);
        return;
      }
      const data = await entry.loader();
      const stale =
        this.generation(entry.id) !== entry.generation ||
        this.inflight.get(entry.key)?.promise !== entry.promise;
      if (!stale) {
        this.store({ id: entry.id } as Email, entry.key, data, entry.protectedIds);
      }
      if (this.inflight.get(entry.key)?.promise === entry.promise) {
        this.inflight.delete(entry.key);
      }
      if (!entry.settled) {
        entry.settled = true;
        entry.resolve({ data, stale, key: entry.key });
      }
    } catch (error) {
      if (this.inflight.get(entry.key)?.promise === entry.promise) {
        this.inflight.delete(entry.key);
      }
      if (!entry.settled) {
        entry.settled = true;
        entry.reject(error);
      }
    }
  }

  get size() {
    return this.entries.size;
  }

  get inflightCount() {
    return this.inflight.size;
  }

  get queuedCount() {
    return this.foregroundQueue.length + this.backgroundQueue.length;
  }

  get foregroundQueuedCount() {
    return this.foregroundQueue.length;
  }

  get backgroundQueuedCount() {
    return this.backgroundQueue.length;
  }

  get activeCount() {
    return this.active;
  }

  get activeBackgroundCount() {
    return this.activeBackground;
  }

  get droppedBackgroundCount() {
    return this.droppedBackground;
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
    const desired: LoadPriority = priority ? "foreground" : "background";
    const current = this.inflight.get(key);
    if (current && current.id === email.id) {
      if (desired === "foreground" && current.priority === "background" && !current.started) {
        // Promote a queued background request in place; never duplicate it.
        const queued = this.backgroundQueue.find(
          entry => entry.key === key && entry.promise === current.promise,
        );
        if (queued && !queued.started) {
          const index = this.backgroundQueue.indexOf(queued);
          if (index >= 0) this.backgroundQueue.splice(index, 1);
          queued.priority = "foreground";
          this.foregroundQueue.unshift(queued);
          current.priority = "foreground";
        }
      }
      return current.promise;
    }
    // A different location for the same message supersedes queued old tasks.
    this.cancelQueuedForId(email.id, key);
    const generation = this.generation(email.id);
    let resolve!: (result: HydrationLoadResult) => void;
    let reject!: (error: unknown) => void;
    const promise = new Promise<HydrationLoadResult>((res, rej) => {
      resolve = res;
      reject = rej;
    });
    const entry: QueueEntry = {
      id: email.id,
      key,
      generation,
      priority: desired,
      loader,
      protectedIds,
      started: false,
      settled: false,
      resolve,
      reject,
      promise,
    };
    this.inflight.set(key, { id: email.id, key, promise, priority: desired, started: false });
    if (desired === "foreground") {
      this.foregroundQueue.unshift(entry);
    } else {
      if (this.backgroundQueue.length >= this.maxBackgroundQueued) {
        const evicted = this.backgroundQueue.shift();
        if (evicted) {
          this.droppedBackground += 1;
          this.settleStale(evicted);
        }
      }
      this.backgroundQueue.push(entry);
    }
    this.pump();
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
