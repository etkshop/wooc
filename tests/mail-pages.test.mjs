import test from "node:test";
import assert from "node:assert/strict";
import {mergePage,patchRow} from "../src/app/pageState.ts";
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
