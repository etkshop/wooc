import test from "node:test";
import assert from "node:assert/strict";
import {hasMailDragStarted,MAIL_DRAG_THRESHOLD} from "../src/app/mailDrag.ts";

test("normal click remains a click at any screen coordinate",()=>{
  for(const origin of [{x:0,y:0},{x:450,y:200},{x:1800,y:960}]){
    assert.equal(hasMailDragStarted(origin,origin),false);
    assert.equal(hasMailDragStarted(origin,{x:origin.x+1,y:origin.y+2}),false);
    assert.equal(hasMailDragStarted(origin,{x:origin.x-3,y:origin.y-4}),false);
  }
});
test("actual movement reaches the threshold in every direction",()=>{
  const origin={x:540,y:360};
  assert.equal(hasMailDragStarted(origin,{x:origin.x+MAIL_DRAG_THRESHOLD-1,y:origin.y}),false);
  for(const [x,y] of [[7,0],[-7,0],[0,7],[0,-7],[5,5]]){
    assert.equal(hasMailDragStarted(origin,{x:origin.x+x,y:origin.y+y}),true);
  }
});
