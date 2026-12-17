import test from "node:test";
import assert from "node:assert/strict";
import {mergePage,patchRow} from "../src/app/pageState.ts";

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
