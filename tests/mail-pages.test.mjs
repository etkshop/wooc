import test from "node:test";
import assert from "node:assert/strict";
import {isFreshArrival,mergePage,patchRow,retainEqualCounters} from "../src/app/pageState.ts";
import {MAX_SEARCH_HISTORY,addSearchHistory,parseSearchHistory,removeSearchHistory} from "../src/app/searchHistory.ts";
import {computeMailStatus} from "../src/app/mailStatus.ts";
import {
  applyTemplateVariables,
  appendSignatureText,
  escapeHtml,
  splitAddresses,
  stripUnknownTemplateVariables,
  textToHtml,
  validEmail,
} from "../src/app/components/sanitize.ts";
import {EMPTY_SEARCH_FILTERS, activeFilterCount, searchFiltersActive} from "../src/app/components/workspaceTypes.ts";

const key = row => String(row.id);
const revision = row => row.rev;
const patch = (item,include) => rows => patchRow(rows,item,key,revision,include);
const original = {id:1,rev:1,uid:7};
const neighbor = {id:2,rev:2,uid:7};

test("a move committed during page load beats a stale response",()=>{
  const move = patch({...original,rev:2},false);
  assert.deepEqual(mergePage([neighbor],[original,neighbor],key,[move]),[neighbor]);
});
test("duplicate events preserve row references and pagination",()=>{
  const changed = {...original,rev:3,uid:42};
  const page = mergePage([original,neighbor],[neighbor,{id:3,rev:1}],key,[patch(changed,true)]);
  assert.equal(page.length,3);
  assert.equal(page[1],neighbor);
  assert.equal(page[0],changed);
  assert.equal(patch(changed,true)(page),page);
  assert.equal(patch(original,false)(page),page);
});
test("an incoming header stays visible while fetching the next page",()=>{
 const add=patch(neighbor,true);
 const page=mergePage(add([original]),[original,{id:3,rev:1}],key,[add]);
 assert.deepEqual(page.map(key),["2","1","3"]);
});
test("template variables substitute known values and never invent unknown ones",()=>{
  const vars={recipient_name:"  Иван  ",recipient_email:"ivan@example.test",organization:undefined};
  assert.equal(
    applyTemplateVariables("Здравствуйте, {{ recipient_name }} <{{recipient_email}}> {{organization}}!", vars),
    "Здравствуйте, Иван <ivan@example.test> !",
  );
  assert.equal(stripUnknownTemplateVariables("Дата: {{current_date}}"), "Дата: ");
});
test("recipient validation and splitting use the shared sanitize helpers",()=>{
  assert.equal(validEmail("ivan@example.test"),true);
  assert.equal(validEmail("ivan@example"),false);
  assert.equal(validEmail("ivan@example.test\r\nBcc: x@y.z"),false);
  assert.deepEqual(splitAddresses("a@x.test; b@y.test, a@x.test"),["a@x.test","b@y.test"]);
});
test("plain text is escaped and signature append is idempotent",()=>{
  assert.equal(escapeHtml(`<a href="x">&</a>`),"&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;");
  assert.equal(textToHtml("one\n<script>x</script>"),"one<br>&lt;script&gt;x&lt;/script&gt;");
  const once=appendSignatureText("Текст письма","С уважением, Иван");
  assert.equal(once,"Текст письма\n\n-- \nС уважением, Иван");
  assert.equal(appendSignatureText(once,"С уважением, Иван"),once);
});
test("advanced search counts only active filters",()=>{
  assert.equal(activeFilterCount(EMPTY_SEARCH_FILTERS),0);
  assert.equal(searchFiltersActive(EMPTY_SEARCH_FILTERS,""),false);
  const filters={...EMPTY_SEARCH_FILTERS,query:"договор",subject:"Счёт",labels:[1,2],unread:true};
  assert.equal(activeFilterCount(filters),4);
  assert.equal(searchFiltersActive(EMPTY_SEARCH_FILTERS,"договор"),true);
});

test("compact mail HTML hides known quote and signature markup without touching CSP",async()=>{
  const {COMPACT_HTML_CSP,compactMailStyle}=await import("../src/app/components/compactMail.ts");
  const css=compactMailStyle(true,true,true);
  assert.match(css,/blockquote/);
  assert.match(css,/\.gmail_quote/);
  assert.match(css,/\.moz-signature/);
  assert.match(css,/\.yandex_quote/);
  assert.match(css,/\.mailru-quote/);
  assert.match(css,/\.OutlookMessageHeader/);
  assert.match(css,/\[data-smartmail='gmail_signature'\]/);
  assert.match(css,/display:none!important/);
  assert.equal(compactMailStyle(false,false,false).includes("display:none!important"),false);
  assert.equal(COMPACT_HTML_CSP.includes("script-src 'none'"),true);
  assert.equal(COMPACT_HTML_CSP.includes("img-src data:"),true);
});

test("draft attachment helper enforces the shared 16 MB limit",async()=>{
  const {addDraftAttachments,draftAttachmentsSize,MAX_DRAFT_ATTACHMENT_BYTES}=await import("../src/app/components/draftAttachments.ts");
  const file=(name,size)=>({name,type:"text/plain",size,arrayBuffer:async()=>new Uint8Array([1,2,3]).buffer});
  const ok=await addDraftAttachments([], [file("a.txt",3)]);
  assert.equal(ok.error,undefined);
  assert.equal(ok.attachments.length,1);
  assert.equal(draftAttachmentsSize(ok.attachments),3);
  const tooBig=await addDraftAttachments([], [file("big.bin",MAX_DRAFT_ATTACHMENT_BYTES+1)]);
  assert.ok(tooBig.error);
  assert.equal(tooBig.attachments.length,0);
});


test("search history keeps only the latest unique non-empty completed queries",()=>{
  assert.deepEqual(parseSearchHistory(null),[]);
  assert.deepEqual(parseSearchHistory("not json"),[]);
  assert.deepEqual(parseSearchHistory(JSON.stringify(["  ", "УТ-11036", 42, "УТ-11036", "счёт"])),["УТ-11036","счёт"]);
  let history=[];
  for(let i=0;i<MAX_SEARCH_HISTORY+5;i++)history=addSearchHistory(history,`запрос ${i}`);
  assert.equal(history.length,MAX_SEARCH_HISTORY);
  assert.equal(history[0],`запрос ${MAX_SEARCH_HISTORY+4}`);
  assert.equal(history.at(-1),`запрос 5`);
  const repeated=addSearchHistory(history,"запрос 8");
  assert.equal(repeated[0],"запрос 8");
  assert.equal(repeated.length,MAX_SEARCH_HISTORY);
  assert.equal(new Set(repeated).size,MAX_SEARCH_HISTORY);
  assert.equal(addSearchHistory(repeated,"   "),repeated);
  assert.deepEqual(removeSearchHistory(repeated,"запрос 8").includes("запрос 8"),false);
});

test("mail status never claims global sync from one ready folder or partial data",()=>{
  const base={
    savedAccounts:[{login:"one@example.test"},{login:"two@example.test"}],
    activeLogins:["one@example.test","two@example.test"],
    remoteFolders:[
      {account:"one@example.test",name:"INBOX",attributes:[]},
      {account:"one@example.test",name:"Sent",attributes:[]},
      {account:"two@example.test",name:"INBOX",attributes:[]},
      {account:"two@example.test",name:"Archive",attributes:[]},
    ],
    syncProgress:[
      {account:"one@example.test",folder:"INBOX",status:"ready"},
      {account:"one@example.test",folder:"Sent",status:"ready"},
      {account:"two@example.test",folder:"INBOX",status:"ready"},
      {account:"two@example.test",folder:"Archive",status:"ready"},
    ],
    outbox:[],
    moveJobs:[],
    inlinePending:0,
    online:true,
  };
  assert.equal(computeMailStatus(base).state,"synced");
  assert.equal(computeMailStatus({...base,syncProgress:base.syncProgress.slice(0,1)}).state,"unknown");
  assert.equal(computeMailStatus({...base,activeLogins:["one@example.test"]}).state,"unknown");
  assert.equal(computeMailStatus({...base,online:false}).state,"local");
  assert.equal(computeMailStatus({...base,syncProgress:[...base.syncProgress.slice(0,3),{account:"one@example.test",folder:"Sent",status:"syncing"}]}).state,"syncing");
  assert.equal(computeMailStatus({...base,outbox:[{status:"queued"}]}).state,"sending");
  assert.equal(computeMailStatus({...base,outbox:[{status:"uncertain"}]}).state,"attention");
  assert.equal(computeMailStatus({...base,moveJobs:[{phase:"review"}]}).state,"attention");
  assert.equal(computeMailStatus({...base,moveJobs:[{phase:"verify"}]}).state,"syncing");
  assert.equal(computeMailStatus({...base,inlinePending:1}).state,"sending");
});

test("only visible live arrivals with a newer stable revision are highlighted",()=>{
  assert.equal(isFreshArrival({origin:"live-arrival",local_id:7,revision:3},{previousRevision:2,visible:true}),true);
  assert.equal(isFreshArrival({origin:"live-arrival",local_id:7,revision:2},{previousRevision:2,visible:true}),false);
  assert.equal(isFreshArrival({origin:"live-baseline",local_id:7,revision:3},{previousRevision:2,visible:true}),false);
  assert.equal(isFreshArrival({origin:"live-arrival",local_id:7,revision:3},{previousRevision:2,visible:false}),false);
  assert.equal(isFreshArrival({local_id:7,revision:3},{previousRevision:2,visible:true}),false);
});


test("unchanged folder counts retain identity regardless of property order",()=>{
  const counts={"INBOX":7,"Orders":2};
  assert.equal(retainEqualCounters(counts,{"Orders":2,"INBOX":7}),counts);
  assert.notEqual(retainEqualCounters(counts,{"INBOX":8,"Orders":2}),counts);
  assert.notEqual(retainEqualCounters(counts,{"INBOX":7}),counts);
  assert.notEqual(retainEqualCounters(counts,{"INBOX":7,"Sent":2}),counts);
  const empty={};
  assert.equal(retainEqualCounters(empty,{}),empty);
});
