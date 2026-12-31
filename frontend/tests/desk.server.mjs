// The quick chat and the island against the real core.
import assert from "node:assert/strict";
import { test, shot, call, openCrew, until, say, typed, turns, ended } from "./server-kit.mjs";

const address = (server, page) => { const url = new URL(page, server.page); url.hash = `token=${server.token}`; return url.href; };
const openQuick = async (page, server) => {
  await page.setViewportSize({ width: 400, height: 580 });
  await page.goto("about:blank");
  await page.goto(address(server, "/?quick"));
  // Before the view comes, a click does nothing.
  await page.waitForSelector("#title .avatar");
};

await test("the quick chat talks to the bot that the person picks there", async ({ page, server }) => {
  const [, rex] = await openCrew(page, server, "Nova", "Rex");
  await openQuick(page, server);
  await page.click("#title");
  await page.click("#palette-list >> text=Rex");
  await page.waitForFunction(() => document.getElementById("title").textContent === "Rex");
  await typed(page, "hello from the quick chat");
  const [turn] = await until(() => turns(server, rex), ended);
  assert.equal(turn.prompt, "hello from the quick chat");
  await page.waitForSelector(".message.latest .reply");
  await shot(page, "quick");
});

await test("a part of the screen goes to the bot as a picture", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await openQuick(page, server);
  await page.click("#plus");
  await page.click("#pick-screen");
  await page.waitForSelector(".attached-picture img");
  await typed(page, "what is this");
  const [turn] = await until(() => turns(server, nova), ended);
  assert.match(turn.answer, /I see image\/png\./);
  assert.deepEqual(turn.attached.map((file) => file.path), ["attached/Screen.png"]);
  await page.waitForSelector(".message.latest .reply");
  await shot(page, "quick-picture");
});

await test("the island shows a waiting action, and its Refuse stops the action", async ({ page, server }) => {
  const [nova] = await openCrew(page, server, "Nova");
  await page.setViewportSize({ width: 460, height: 480 });
  await page.goto("about:blank");
  await page.goto(address(server, "/island.html"));
  await call(server, "send_prompt", { bot: nova, text: "run npm install left-pad" });
  await page.waitForSelector("#right .count", { state: "attached" });
  await page.hover("#island");
  await page.waitForSelector(".ask pre >> text=npm install left-pad");
  await shot(page, "island");
  await page.click(".push:not(:disabled) >> text=Refuse");
  await page.waitForSelector(".ask", { state: "detached" });
  await until(() => turns(server, nova), ended);
  assert.equal((await call(server, "view")).approvals.length, 0);
  // The core checks it too, and not only the page.
  await call(server, "send_prompt", { bot: nova, text: "run rm -r build" });
  await page.waitForSelector("#right .count", { state: "attached" });
  await page.hover("#island");
  await page.waitForSelector(".push:not(:disabled) >> text=Open in Crewdy");
  const { approvals: [{ id }] } = await call(server, "view");
  await assert.rejects(call(server, "decide_approval", { id, decision: "once", glance: true }), /Open this action in Crewdy/);
  await call(server, "decide_approval", { id, decision: "refuse", glance: true });
  await until(() => turns(server, nova), ended);
});

await test("the keys and the held key keep only known values", async ({ server }) => {
  const values = await call(server, "settings");
  assert.deepEqual([values.island, values.quick_keys, values.hold_key], [true, "ctrl+option+space", ""]);
  await call(server, "set_settings", { settings: { ...values, quick_keys: "", hold_key: "fn" } });
  await assert.rejects(call(server, "set_settings", { settings: { ...values, quick_keys: "cmd+q" } }), /does not know these keys/);
  await assert.rejects(call(server, "set_settings", { settings: { ...values, hold_key: "a" } }), /does not know this key/);
  assert.equal((await call(server, "settings")).hold_key, "fn");
  const checks = await call(server, "run_checks");
  assert.equal(checks.find((line) => line.id === "typing").status, "needs");
});
