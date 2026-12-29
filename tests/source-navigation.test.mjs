import test from "node:test";
import assert from "node:assert/strict";
import {mailOrigin,originMatches,sourceWorkspace} from "../src/app/sourceNavigation.ts";
test("return target is scoped to mailbox identity even when local id changes",()=>{
 const mail={id:-1,account:"a",remote:{folder:"INBOX",uid:1,validity:2}};
 const origin=mailOrigin("control",mail);
 assert.equal(originMatches(origin,{...mail,id:9}),true);
 assert.equal(originMatches(origin,{...mail,account:"b"}),false);
 assert.equal(originMatches(origin,{...mail,remote:{...mail.remote,validity:3}}),false);
 assert.equal(originMatches(origin,null),false);
});
test("global search is the origin when opened over CRM",()=>{
 assert.equal(sourceWorkspace({search:true,crm:true,control:false,analytics:false}),"search");
 assert.equal(sourceWorkspace({search:false,crm:false,control:true,analytics:false}),"control");
 assert.equal(sourceWorkspace({search:false,crm:false,control:false,analytics:false}),null);
});
