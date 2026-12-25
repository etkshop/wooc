import test from "node:test";
import assert from "node:assert/strict";
import {createLatestRequestGuard} from "../src/app/customerProfileRequests.ts";

test("active customer profile request from previous card is ignored after switching", async () => {
  const profileRequests = createLatestRequestGuard();
  const aiRequests = createLatestRequestGuard();
  let displayed = "org-1";
  const profileState = {orgId: null, data: null};
  const aiState = {orgId: null, data: null};

  const load = async (orgId, delay, payload) => {
    const token = profileRequests.begin();
    await new Promise(resolve => setTimeout(resolve, delay));
    if (!profileRequests.isCurrent(token)) return;
    profileState.orgId = orgId;
    profileState.data = payload;
  };
  const summarize = async (orgId, delay, payload) => {
    const token = aiRequests.begin();
    await new Promise(resolve => setTimeout(resolve, delay));
    if (!aiRequests.isCurrent(token)) return;
    aiState.orgId = orgId;
    aiState.data = payload;
  };

  const slowFirst = load("org-1", 30, "profile-1");
  displayed = "org-2";
  profileRequests.cancel();
  aiRequests.cancel();
  const fastSecond = load("org-2", 5, "profile-2");
  const staleAi = summarize("org-1", 25, "summary-1");
  aiRequests.cancel();
  const freshAi = summarize("org-2", 10, "summary-2");
  await Promise.all([slowFirst, fastSecond, staleAi, freshAi]);
  assert.equal(displayed, "org-2");
  assert.deepEqual(profileState, {orgId: "org-2", data: "profile-2"});
  assert.deepEqual(aiState, {orgId: "org-2", data: "summary-2"});
});
