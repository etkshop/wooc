import test from "node:test";
import assert from "node:assert/strict";
import {compactMailDate,managerLabelIsRedundant} from "../src/app/mailPresentation.ts";
test("mail date display preserves unknown formats and removes seconds",()=>{
  assert.equal(compactMailDate("29.12.2026, 13:15:31","Сегодня"),"13:15");
  assert.equal(compactMailDate("28.12.2026, 11:33:15","Вчера"),"11:33");
  assert.equal(compactMailDate("25.12.2026, 08:05:01","Декабрь"),"25.12.2026");
  assert.equal(compactMailDate("11:42","Сегодня"),"11:42");
});
test("manager badge hidden only in matching folder outside search",()=>{
  assert.equal(managerLabelIsRedundant("Шевченко","шевченко",false),true);
  assert.equal(managerLabelIsRedundant("Шевченко","Олеся",false),false);
  assert.equal(managerLabelIsRedundant("Шевченко","Шевченко",true),false);
  assert.equal(managerLabelIsRedundant("Шевченко",undefined,false),false);
});
