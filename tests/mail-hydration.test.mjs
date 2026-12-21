import test from "node:test";
import assert from "node:assert/strict";
import {
  MailHydrationCache,
  applyMailHydration,
  createRefreshScheduler,
  estimateHydrationChars,
  mailCacheKey,
} from "../src/app/mailHydration.ts";
import { COMPACT_HTML_CSP, compactMailDocument } from "../src/app/components/compactMail.ts";

const makeEmail = (id = 1, extra = {}) => ({
  id,
  revision: 1,
  account: "smtp:[\"imap.example.test\",993,\"user@example.test\"]",
  remote: { account: "account", folder: "INBOX", validity: 7, uid: 10 + id },
  body: "",
  html: null,
  segments: [],
  preview: "header preview",
  attachments: [],
  attachment: false,
  bodyPending: true,
  ...extra,
});

const hydration = (extra = {}) => ({
  text: "Привет из тела письма",
  html: "<p>Привет из тела письма</p>",
  segments: [
    { kind: "body", text: "Привет из тела письма" },
    { kind: "quote", text: "Цитата" },
  ],
  attachments: [],
  body_cached: true,
  ...extra,
});

const deferred = () => {
  let resolve, reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
};

const flush = () => new Promise(resolve => setImmediate(resolve));

test("mail cache key ignores header revision but tracks remote location", () => {
  const email = makeEmail(5);
  assert.equal(mailCacheKey(email), mailCacheKey({ ...email, body: "other body" }));
  assert.equal(mailCacheKey(email), mailCacheKey({ ...email, revision: 2, unread: false, starred: true }));
  assert.notEqual(mailCacheKey(email), mailCacheKey({ ...email, remote: { ...email.remote, uid: 99 } }));
  assert.notEqual(mailCacheKey(email), mailCacheKey({ ...email, remote: { ...email.remote, folder: "Sent" } }));
  assert.notEqual(mailCacheKey(email), mailCacheKey({ ...email, remote: null }));
});

test("applying full hydration updates body fields and is idempotent", () => {
  const email = makeEmail(2, { preview: "old preview" });
  const data = hydration({
    attachments: [
      { id: 4, filename: "invoice.pdf", mime_type: "application/pdf", size: 10, section: "1", stored: true },
    ],
  });
  const next = applyMailHydration(email, data);
  assert.notEqual(next, email);
  assert.equal(next.body, data.text);
  assert.equal(next.html, data.html);
  assert.equal(next.segments, data.segments);
  assert.equal(next.attachments, data.attachments);
  assert.equal(next.attachment, true);
  assert.equal(next.attachmentError, false);
  assert.equal(next.bodyPending, false);
  assert.equal(next.preview, "Привет из тела письма");
  assert.equal(applyMailHydration(next, data), next);
});

test("partial hydration keeps body and marks pending", () => {
  const email = makeEmail(3, { body: "previous", segments: [{ kind: "body", text: "previous" }] });
  const data = hydration({ text: "", html: null, segments: [], body_cached: false });
  const next = applyMailHydration(email, data);
  assert.equal(next.body, "previous");
  assert.equal(next.segments, email.segments);
  assert.equal(next.bodyPending, true);
  assert.equal(next.attachment, false);
  assert.equal(applyMailHydration(next, data), next);
});

test("hydration preview falls back to text and header preview", () => {
  const email = makeEmail(4, { preview: "header preview" });
  const fromText = applyMailHydration(
    email,
    hydration({ segments: [{ kind: "quote", text: "only quote" }], text: "  text   fallback  " }),
  );
  assert.equal(fromText.preview, "text fallback");
  const empty = applyMailHydration(
    email,
    hydration({ segments: [], text: "" }),
  );
  assert.equal(empty.preview, "header preview");
});

test("cache deduplicates concurrent loads and limits concurrency", async () => {
  const cache = new MailHydrationCache(10, 100_000, 2);
  const started = [];
  let active = 0;
  let maxActive = 0;
  const gates = new Map();
  const loaders = [1, 2, 3, 4].map(id => {
    const gate = deferred();
    gates.set(id, gate);
    return () => {
      started.push(id);
      active += 1;
      maxActive = Math.max(maxActive, active);
      return gate.promise.then(data => {
        active -= 1;
        return data;
      });
    };
  });
  const emails = [1, 2, 3, 4].map(id => makeEmail(id));
  const first = cache.load(emails[0], loaders[0]);
  const duplicate = cache.load(emails[0], loaders[0]);
  assert.equal(first, duplicate);
  const pending = [first, cache.load(emails[1], loaders[1]), cache.load(emails[2], loaders[2]), cache.load(emails[3], loaders[3])];
  await flush();
  assert.deepEqual(started.sort(), [1, 2]);
  assert.equal(cache.inflightCount, 4);
  assert.equal(cache.queuedCount, 2);
  gates.get(1).resolve(hydration());
  await flush();
  assert.deepEqual(started.sort(), [1, 2, 3]);
  gates.get(2).resolve(hydration());
  await flush();
  assert.deepEqual(started.sort(), [1, 2, 3, 4]);
  gates.get(3).resolve(hydration());
  gates.get(4).resolve(hydration());
  const results = await Promise.all(pending);
  assert.equal(maxActive, 2);
  assert.equal(cache.size, 4);
  assert.equal(cache.inflightCount, 0);
  assert.equal(cache.queuedCount, 0);
  assert.ok(results.every(result => result.stale === false));
});

test("invalidation rejects in-flight results from the old generation", async () => {
  const cache = new MailHydrationCache();
  const email = makeEmail(6);
  const oldGate = deferred();
  const oldLoad = cache.load(email, () => oldGate.promise);
  await flush();
  cache.invalidate(email.id);
  assert.equal(cache.has(email), false);
  const fresh = cache.load(email, async () => hydration({ text: "fresh" }));
  assert.notEqual(fresh, oldLoad);
  oldGate.resolve(hydration({ text: "stale" }));
  const oldResult = await oldLoad;
  assert.equal(oldResult.stale, true);
  const freshResult = await fresh;
  assert.equal(freshResult.stale, false);
  assert.equal(cache.get(email).text, "fresh");
});

test("invalidating a queued message skips its pending loader", async () => {
  const cache = new MailHydrationCache(10, 100_000, 1);
  const e1 = makeEmail(31);
  const e2 = makeEmail(32);
  const gate = deferred();
  const active = cache.load(e1, () => gate.promise);
  await flush();
  let queuedCalls = 0;
  const queued = cache.load(e2, async () => {
    queuedCalls += 1;
    return hydration();
  });
  assert.equal(cache.queuedCount, 1);
  cache.invalidate(e2.id);
  gate.resolve(hydration());
  await active;
  const staleResult = await queued;
  assert.equal(staleResult.stale, true);
  assert.equal(queuedCalls, 0);
  assert.equal(cache.has(e2), false);
  const fresh = await cache.load(e2, async () => {
    queuedCalls += 1;
    return hydration({ text: "fresh again" });
  });
  assert.equal(fresh.stale, false);
  assert.equal(queuedCalls, 1);
  assert.equal(cache.get(e2).text, "fresh again");
});

test("invalidateAll drops entries and makes queued responses stale", async () => {
  const cache = new MailHydrationCache(2, 100_000, 1);
  const e1 = makeEmail(7);
  const e2 = makeEmail(8);
  cache.set(e1, hydration());
  const gate = deferred();
  const pending = cache.load(e2, () => gate.promise);
  await flush();
  cache.invalidateAll();
  assert.equal(cache.size, 0);
  assert.equal(cache.inflightCount, 0);
  gate.resolve(hydration());
  const result = await pending;
  assert.equal(result.stale, true);
  assert.equal(cache.size, 0);
});

test("cache evicts least recently used entries and protects visible ids", () => {
  const cache = new MailHydrationCache(2, 100_000);
  const e1 = makeEmail(11);
  const e2 = makeEmail(12);
  const e3 = makeEmail(13);
  cache.set(e1, hydration());
  cache.set(e2, hydration());
  assert.ok(cache.get(e1));
  cache.set(e3, hydration());
  assert.equal(cache.has(e1), true);
  assert.equal(cache.has(e2), false);
  assert.equal(cache.has(e3), true);

  const protectedCache = new MailHydrationCache(2, 100_000);
  protectedCache.set(e1, hydration());
  protectedCache.set(e2, hydration());
  protectedCache.set(e3, hydration(), new Set([e2.id]));
  assert.equal(protectedCache.has(e2), true);
  assert.equal(protectedCache.has(e3), true);
  assert.equal(protectedCache.has(e1), false);
  const e4 = makeEmail(14);
  protectedCache.set(e4, hydration(), new Set([e2.id]));
  assert.equal(protectedCache.has(e2), true);
  assert.equal(protectedCache.has(e4), true);
  assert.equal(protectedCache.has(e3), false);
});

test("cache size limit respects char budget and updateIfCached", () => {
  const e1 = makeEmail(21);
  const e2 = makeEmail(22);
  const large = hydration({ text: "x".repeat(600), segments: [] });
  const cache = new MailHydrationCache(10, 1000);
  cache.set(e1, large);
  assert.equal(cache.size, 1);
  assert.equal(cache.chars, estimateHydrationChars(large));
  cache.set(e2, large);
  assert.equal(cache.size, 1);
  assert.equal(cache.has(e2), true);
  assert.equal(cache.has(e1), false);

  assert.equal(cache.updateIfCached(e1, hydration()), false);
  const updated = hydration({ text: "updated body" });
  assert.equal(cache.updateIfCached(e2, updated), true);
  assert.equal(cache.get(e2).text, "updated body");
  assert.equal(cache.invalidate(e2.id), undefined);
  assert.equal(cache.has(e2), false);
  assert.equal(cache.chars, 0);
});

test("refresh scheduler coalesces events and supports flush and cancel", () => {
  const timers = [];
  const fake = {
    set(callback, delay) {
      const handle = { callback, delay, cleared: false };
      timers.push(handle);
      return handle;
    },
    clear(handle) {
      handle.cleared = true;
    },
  };
  let calls = 0;
  const scheduler = createRefreshScheduler(() => {
    calls += 1;
  }, 120, fake);
  scheduler.schedule();
  scheduler.schedule();
  assert.equal(timers.length, 1);
  assert.equal(timers[0].delay, 120);
  assert.equal(scheduler.pending, true);
  assert.equal(calls, 0);
  timers[0].callback();
  assert.equal(calls, 1);
  assert.equal(scheduler.pending, false);

  scheduler.schedule();
  scheduler.flush();
  assert.equal(calls, 2);
  assert.equal(timers[1].cleared, true);
  assert.equal(scheduler.pending, false);

  scheduler.schedule();
  scheduler.cancel();
  assert.equal(timers[2].cleared, true);
  assert.equal(scheduler.pending, false);
  scheduler.flush();
  assert.equal(calls, 2);
});

test("compact mail documents are cached per variant and keep CSP intact", () => {
  const html = "<p>Body</p><blockquote>Quote</blockquote>";
  const first = compactMailDocument(html, true, true, false);
  const second = compactMailDocument(html, true, true, false);
  assert.equal(first, second);
  assert.equal(first.startsWith(COMPACT_HTML_CSP), true);
  assert.equal(first.includes(html), true);
  assert.match(first, /blockquote[^}]*\{display:none!important\}/);
  const dark = compactMailDocument(html, false, true, false);
  assert.notEqual(first, dark);
  assert.match(dark, /color-scheme:dark/);
  assert.equal(COMPACT_HTML_CSP.includes("script-src 'none'"), true);
});


test("selected mail overtakes queued archive hydration without cancelling an active read", async () => {
  const cache = new MailHydrationCache(10, 100_000, 1);
  const gate = deferred();
  const started = [];
  const first = cache.load(makeEmail(71), () => { started.push(71); return gate.promise; });
  const queued = cache.load(makeEmail(72), async () => { started.push(72); return hydration(); });
  const visible = cache.load(makeEmail(73), async () => { started.push(73); return hydration(); }, new Set([73]), true);
  await flush();
  assert.deepEqual(started, [71]);
  gate.resolve(hydration());
  await Promise.all([first, queued, visible]);
  assert.deepEqual(started, [71, 73, 72]);
});


test("marking a selected mail read does not discard its in-flight body", async () => {
  const cache = new MailHydrationCache(10, 100000, 1);
  const gate = deferred();
  const email = makeEmail(81);
  let reads = 0;
  const first = cache.load(email, () => { reads++; return gate.promise; });
  const markedRead = { ...email, revision: 2, unread: false };
  const second = cache.load(markedRead, async () => { reads++; return hydration(); });
  gate.resolve(hydration({ text: "loaded body" }));
  const [a,b] = await Promise.all([first,second]);
  assert.equal(reads,1);
  assert.equal(a.stale,false);
  assert.equal(b.stale,false);
  assert.equal(cache.get(markedRead).text,"loaded body");
});

test("partial attachment refresh never puts already displayed text back into loading", () => {
  const email=applyMailHydration(makeEmail(82),hydration());
  const partial=hydration({text:"",html:null,segments:[],body_cached:false});
  const next=applyMailHydration(email,partial);
  assert.equal(next.bodyPending,false);
  assert.equal(next.body,email.body);
});
