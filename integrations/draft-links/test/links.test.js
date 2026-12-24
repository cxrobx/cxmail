import test from "node:test";
import assert from "node:assert/strict";
import worker from "../index.js";
const id = "0278e6ec-4dd4-4661-bd7e-b1cf34edb637";
const env = new Proxy({ LINK_APP_ID: "ABCDEFGHIJ.app.cxmail.remote" }, {
  get(target, key) {
    if (key === "LINK_APP_ID" || key === "LINK_MAC_APP_ID") return target[key];
    throw new Error(`Public metadata accessed an unexpected binding: ${String(key)}`);
  }
});
const both = { LINK_APP_ID: "ABCDEFGHIJ.app.cxmail.remote", LINK_MAC_APP_ID: "ABCDEFGHIJ.app.cxmail.desktop" };
const get = (path, method = "GET", config = env) => worker.fetch(new Request(`https://links.example.com${path}`, { method }), config);
test("association advertises only draft and campaign links", async () => {
  const r = await get("/.well-known/apple-app-site-association");
  assert.equal(r.status, 200);
  assert.deepEqual(await r.json(), { applinks: { details: [{ appIDs: [env.LINK_APP_ID], components: [{ "/": "/draft/*" }, { "/": "/campaigns/*" }] }] } });
});
test("a Mac app joins the association only when configured, and a bad one serves nothing", async () => {
  const path = "/.well-known/apple-app-site-association";
  assert.deepEqual((await (await get(path, "GET", both)).json()).applinks.details[0].appIDs, [both.LINK_APP_ID, both.LINK_MAC_APP_ID]);
  assert.equal((await get(path, "GET", { ...both, LINK_MAC_APP_ID: "com.no.team" })).status, 404);
});
test("all UUIDs get the generic fallback; no existence oracle or network access", async () => {
  for (const draft of [id, "00000000-0000-0000-0000-000000000000"]) {
    const r = await get(`/draft/${draft}`);
    assert.equal(r.status, 200);
    const body = await r.text();
    const target = `cxmail://draft/${draft}`;
    assert.ok(body.includes(`href="${target}"`));
    assert.ok(body.includes(`location.replace(${JSON.stringify(target)})`));
    assert.ok(body.includes("Mac or iPhone"));
    assert.ok(body.includes("Open Link"));
    assert.ok(!body.includes("<img") && !body.includes("https://"));
    assert.equal(r.headers.get("Cache-Control"), "no-store");
    assert.equal(r.headers.get("Referrer-Policy"), "no-referrer");
    assert.ok(r.headers.get("Content-Security-Policy").includes("default-src 'none'"));
  }
});
test("strict paths, methods and configuration", async () => {
  for (const path of ["/", "/api/drafts", `/draft/${id}/`, `/draft/${id}?token=x`, "/draft/<script>", `/draft/${id.toUpperCase()}`])
    assert.equal((await get(path)).status, 404, path);
  assert.equal((await get(`/draft/${id}`, "POST")).status, 404);
  assert.equal((await get(`/draft/${id}`, "GET", {})).status, 404);
  const head = await get(`/draft/${id}`, "HEAD");
  assert.equal(head.status, 200); assert.equal(await head.text(), "");
});

test("campaign handoff is navigation only and never resolves a plan", async () => {
  for (const campaign of ["cmp_" + "0".repeat(32), "cmp_" + "ab".repeat(16)]) {
    const path = "/campaigns/" + campaign;
    const r = await get(path);
    assert.equal(r.status, 200);
    const body = await r.text();
    const target = `cxmail://campaigns/${campaign}/plan`;
    assert.ok(body.includes(`href="${target}"`));
    assert.ok(body.includes(`location.replace(${JSON.stringify(target)})`));
    assert.ok(body.includes("Mac or iPhone"));
    assert.ok(body.includes("Open Link"));
    assert.doesNotMatch(body, /https?:|\/api\/|\.ts\.net|fetch\(|@/);
    assert.equal(r.headers.get("Cache-Control"), "no-store");
    assert.equal(r.headers.get("Referrer-Policy"), "no-referrer");
    assert.ok(r.headers.get("Content-Security-Policy").includes("default-src 'none'"));
    const head = await get(path, "HEAD");
    assert.equal(head.status, 200);
    assert.equal(await head.text(), "");
    for (const suffix of ["/", "/approve", "/plan", "/resume", "?id=x", "?", "#x", "%2F", "a"])
      assert.equal((await get(path + suffix)).status, 404);
    for (const invalid of [path.toUpperCase(), path.slice(0,-1), path.replace("cmp_", "%63mp_"), "/api/campaign-plan", "/campaigns/settings"])
      assert.equal((await get(invalid)).status, 404);
    assert.equal((await get(path, "POST")).status, 404);
  }
});
