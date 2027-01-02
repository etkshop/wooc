import test from "node:test";
import assert from "node:assert/strict";
import { initialWorkManagerIds, normalizeWorkManagerIds, activeWorkManagerIds, managerFilter, savedManagerFilter, PERSONAL_MANAGERS, indexMailMarkers } from "../src/app/workManagerScope.ts";

test("initial scope migrates legacy names once and thereafter uses stable CRM IDs",()=>{
  const managers=[{id:1,name:"Шевченко",active:true},{id:2,name:"Общие",active:true},{id:3,name:"Другой",active:true},{id:4,name:"Шевченко",active:false}];
  assert.deepEqual(initialWorkManagerIds(null,managers),[1,2]);
  assert.deepEqual(initialWorkManagerIds("[1,2]",managers.map(m=>({...m,name:"Новое имя"}))),[1,2]);
  assert.deepEqual(initialWorkManagerIds("[1,4,99]",managers),[1]);
  assert.deepEqual(initialWorkManagerIds("[4,99]",managers),[]);
  assert.deepEqual(activeWorkManagerIds([2,4,99,2],managers),[2]);
  assert.deepEqual(initialWorkManagerIds("[]",managers),[]);
  assert.deepEqual(initialWorkManagerIds("invalid",managers),[]);
  assert.deepEqual(initialWorkManagerIds(null,[]),[]);
});
test("personal, explicit manager and all scopes remain distinct; invalid scope fails closed",()=>{
  assert.deepEqual(normalizeWorkManagerIds([5,2,5,-1,0,"4",null,1.5]),[2,5]);
  assert.deepEqual(managerFilter(PERSONAL_MANAGERS,[2,5]),{managerId:null,managerIds:[2,5]});
  assert.deepEqual(managerFilter(PERSONAL_MANAGERS,[]),{managerId:null,managerIds:[]});
  assert.deepEqual(managerFilter("5",[2]),{managerId:5,managerIds:null});
  assert.deepEqual(managerFilter("",[2]),{managerId:null,managerIds:null});
  assert.deepEqual(managerFilter("invalid",[2]),{managerId:null,managerIds:[]});
  assert.equal(savedManagerFilter('{"managerId":"","version":2}'),"");
  assert.equal(savedManagerFilter('{"managerId":""}'),PERSONAL_MANAGERS);
});
test("mail marker index keeps only valid local IDs with actionable cases",()=>{
  const marker={mailId:12,caseKey:"request_no_response:sales_request:1",title:"Заявка",level:"high",count:1};
  assert.deepEqual(indexMailMarkers([marker,{...marker,mailId:0},{...marker,mailId:13,count:0},{...marker,mailId:14,caseKey:""}]),{12:marker});
});
